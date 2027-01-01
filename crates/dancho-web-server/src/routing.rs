//! Classify each turn independently of legacy request fields and saved pins.
use crate::models::{self, DEEPSEEK, KIMI, LIGHT, Offer, SONNET};
use dancho_protocol::ReasoningEffort::{self, High, Low, Medium};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Task {
    QuickQa,
    Research,
    WritingReports,
    Coding,
    HardReasoning,
}

use Task::{Coding, HardReasoning, QuickQa, Research, WritingReports};

fn classify(text: &str, previous: Option<Task>) -> (Task, ReasoningEffort) {
    let lower = text.to_lowercase();
    let words: Vec<_> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has = |list: &str| list.split_whitespace().any(|w| words.contains(&w));
    let short = words.len() <= 45;
    if has("live today tomorrow news weather днес утре новини актуални прогноза")
    {
        return (Research, Medium);
    }
    let coding_topic = has(
        "java code function функция функцията кода кодът python rust typescript ts javascript sql git postgresql webhook compiler код програмиране конфигурация yaml nginx docker config",
    ) || lower.contains("c++");
    let coding_task = has("debug debugging дебъгни traceback stacktrace")
        || (coding_topic && has("write fix implement refactor напиши поправи"))
        || (has("select") && has("row rows"))
        || words
            .iter()
            .any(|w| w.ends_with("exception") || w.ends_with("error"))
        || lower.contains("stack trace")
        || lower.contains("```");
    if !coding_task && has("latest current") {
        return (Research, Medium);
    }
    if coding_topic || coding_task {
        let complex = has(
            "race concurrency deadlock architecture архитектура concurrent транзакция паралелно конкурентност",
        );
        return (Coding, if complex { High } else { Medium });
    }
    if has(
        "proof prove derive probability conditional optimization tradeoffs architecture logic логика доказателство докажи вероятност минимум минимума уравнение оптимизация архитектура",
    ) || lower.contains("долна граница")
        || lower.contains("step by step")
    {
        return (HardReasoning, High);
    }
    if lower.matches('%').count() >= 2 || has("calculate изчисли пресметни") {
        return (HardReasoning, High);
    }
    if has(
        "search sources reviews research compare official prices citations потърси търси източници източниците форума форум цени сравни проучи",
    ) || lower.contains("://")
    {
        return (Research, Medium);
    }
    if has(
        "report essay article story compose table proposal speech доклад отчет есе статия разказ таблица реч разкажи файл email draft rewrite proofreading редакция правопис proofread friendlier edit имейл редактирай коригирай пренапиши писмо преведи write напиши състави",
    ) || !short
    {
        return (WritingReports, Low);
    }
    if words.len() <= 12
        && matches!(
            words.as_slice(),
            ["and" | "а" | "ами", ..] | ["what" | "how", "about", ..]
        )
        && let Some(task) = previous.filter(|task| *task != QuickQa)
    {
        return (
            task,
            match task {
                HardReasoning => High,
                WritingReports | QuickQa => Low,
                Research | Coding => Medium,
            },
        );
    }
    (QuickQa, Low)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Light,
    Writing,
    LongDoc,
    Vision,
    Voice,
}

pub struct Route {
    pub task: Task,
    pub tier: Tier,
    pub requested: String,
    pub reason: Reason,
    effort: ReasoningEffort,
    chain: Vec<String>,
    pub long: bool,
    pub history_tokens: u32,
    pub notes: Vec<String>,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Explicit,
    Automatic,
    Override,
    Fallback,
}

#[derive(Default, Copy, Clone)]
pub struct Context {
    pub previous: Option<Task>,
    pub images: bool,
    pub documents: bool,
    pub research: bool,
    /// Estimated tokens of the chat history plus this turn.
    pub history_tokens: u32,
}

/// History at or above this is a long pasted chat, such as exam topics pasted one by one.
const LARGE_PASTED_TOKENS: u32 = 20_000;

fn looks_like_exam(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "exam",
        "quiz",
        "изпит",
        "тест",
        "обобщи",
        "summary",
        "summarise",
        "summarize",
    ]
    .iter()
    .any(|word| lower.contains(word))
}

/// Keep models whose window holds the history. If the preferred model is too
/// small, move to one with a larger window instead of dropping early messages.
fn fit_context(chain: Vec<String>, history_tokens: u32, notes: &mut Vec<String>) -> Vec<String> {
    if history_tokens == 0 {
        return chain;
    }
    let fits = |key: &str| models::context_window(key) > history_tokens.saturating_add(8_000);
    let kept: Vec<String> = chain.iter().filter(|key| fits(key)).cloned().collect();
    if kept.len() != chain.len() {
        for key in &chain {
            if !fits(key) {
                notes.push(format!(
                    "{key} skipped: history about {history_tokens} tokens exceeds its {} token window",
                    models::context_window(key)
                ));
            }
        }
    }
    if kept.is_empty() {
        let mut widest = chain;
        widest.sort_by_key(|key| std::cmp::Reverse(models::context_window(key)));
        notes.push("history exceeds every routed window; using the largest window".into());
        widest
    } else {
        kept
    }
}

impl Route {
    pub fn select(text: &str, context: Context, offer: Offer, call: bool) -> Option<Self> {
        let (mut task, mut effort) = classify(text, context.previous);
        if context.research || (context.documents && task == QuickQa) {
            (task, effort) = (Research, Medium);
        }
        let large_pasted = context.history_tokens >= LARGE_PASTED_TOKENS;
        let tier = if call {
            Tier::Voice
        } else if context.images {
            Tier::Vision
        } else if context.documents || looks_like_exam(text) || large_pasted {
            // A document write or a detail lookup over a long pasted chat does
            // not name the exam, so the history size puts it on the long-doc tier.
            Tier::LongDoc
        } else if task == QuickQa {
            Tier::Light
        } else {
            Tier::Writing
        };
        if tier == Tier::Voice {
            effort = Low;
        }
        let order: &[&str] = match tier {
            Tier::Vision => &[DEEPSEEK, LIGHT, SONNET, KIMI],
            // Large pasted study material goes to DeepSeek first, as in 1.0.76.
            Tier::LongDoc if large_pasted => &[DEEPSEEK, LIGHT, KIMI, SONNET],
            Tier::Voice | Tier::Light | Tier::Writing | Tier::LongDoc => {
                &[LIGHT, DEEPSEEK, KIMI, SONNET]
            }
        };
        let available = |key: &&str| {
            models::routable(key, offer)
                && models::profile(key).is_some_and(|p| !context.images || p.image_input)
        };
        let mut chain: Vec<_> = order
            .iter()
            .copied()
            .filter(available)
            .map(str::to_owned)
            .collect();
        // Keep single-provider deployments usable when neither preferred provider exists.
        if chain.is_empty() {
            chain.push([KIMI, DEEPSEEK].into_iter().find(available)?.to_owned());
        }
        let reason = if chain[0] != order[0] {
            Reason::Fallback
        } else if call || context.research {
            Reason::Override
        } else {
            Reason::Automatic
        };
        let mut notes = Vec::new();
        if tier == Tier::LongDoc {
            chain = fit_context(chain, context.history_tokens, &mut notes);
        }
        if chain.is_empty() {
            return None;
        }
        Some(Self {
            task,
            tier,
            requested: order[0].to_owned(),
            reason,
            effort,
            chain,
            long: !call && (context.documents || task == WritingReports),
            history_tokens: context.history_tokens,
            notes,
        })
    }

    /// Drop providers whose breaker is open or whose daily spend cap is reached.
    /// If that would empty the chain, keep it so a reply is still attempted.
    pub fn apply_limits(
        &mut self,
        breaker: &crate::breaker::Breaker,
        spent: &[(crate::breaker::Provider, f64)],
    ) {
        let mut kept = Vec::new();
        for key in &self.chain {
            let Some(provider) = crate::breaker::Provider::of(key) else {
                kept.push(key.clone());
                continue;
            };
            if !breaker.peek(provider) {
                self.notes.push(format!(
                    "{key} skipped: {} breaker {}",
                    provider.name(),
                    breaker.status(provider)
                ));
                continue;
            }
            if let Some(cap) = crate::breaker::daily_cap(provider) {
                let used = spent
                    .iter()
                    .find(|(p, _)| *p == provider)
                    .map_or(0.0, |(_, usd)| *usd);
                if used >= cap {
                    self.notes.push(format!(
                        "{key} skipped: {} daily spend ${used:.4} reached cap ${cap:.4}",
                        provider.name()
                    ));
                    continue;
                }
            }
            kept.push(key.clone());
        }
        if kept.is_empty() {
            self.notes
                .push("every provider is limited; keeping the chain".into());
        } else {
            self.chain = kept;
        }
        if self.chain.first().map(String::as_str) != Some(self.requested.as_str()) {
            self.reason = Reason::Fallback;
        }
    }

    pub fn chain(&self) -> &[String] {
        &self.chain
    }

    pub fn first(&self) -> &str {
        &self.chain[0]
    }

    pub fn next(&self, current: &str) -> Option<&str> {
        let index = self.chain.iter().position(|key| key == current)?;
        self.chain.get(index + 1).map(String::as_str)
    }

    pub fn effort(&self, _model: &str) -> ReasoningEffort {
        self.effort
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{prices, trace::Usage};
    use std::collections::BTreeMap;

    const FULL: Offer = Offer {
        claude: true,
        moonshot: true,
        deepseek: true,
    };

    #[derive(Deserialize)]
    struct Case {
        id: String,
        bucket: Task,
        prompt: String,
        expected_model: String,
        fallback: String,
        effort: String,
    }

    fn cases() -> Vec<Case> {
        serde_json::from_str(include_str!("../tests/eval-set.json")).unwrap()
    }

    #[test]
    fn offline_eval() {
        let cases = cases();
        assert_eq!(cases.len(), 25);
        let mut counts = BTreeMap::new();
        let mut buckets = BTreeMap::new();
        let mut cost = 0.0;
        let usage = Usage {
            input_tokens: 1000,
            output_tokens: 1000,
            ..Usage::default()
        };
        for case in cases {
            let route = Route::select(&case.prompt, Context::default(), FULL, false).unwrap();
            assert_eq!(route.task, case.bucket, "{}", case.id);
            assert_eq!(
                route.chain.first().map(String::as_str),
                Some(case.expected_model.as_str()),
                "{}",
                case.id
            );
            assert_eq!(
                route.chain.get(1).map(String::as_str),
                Some(case.fallback.as_str()),
                "{}",
                case.id
            );
            assert_eq!(format!("{:?}", route.effort), case.effort, "{}", case.id);
            *counts.entry(route.first().to_owned()).or_insert(0) += 1;
            let bucket = serde_json::to_value(case.bucket).unwrap();
            let models = buckets
                .entry(bucket.as_str().unwrap().to_owned())
                .or_insert_with(BTreeMap::new);
            *models.entry(route.first().to_owned()).or_insert(0) += 1;
            cost += prices::cost(route.first(), &usage).unwrap().usd;
        }
        for (bucket, models) in buckets {
            let total = models.values().sum::<usize>();
            println!("{bucket} {total}/{total} {models:?}");
        }
        let baseline = 25.0 * prices::cost("kimi-k3.1-pro-highspeed", &usage).unwrap().usd;
        assert!(cost < baseline / 2.0);
        println!(
            "25/25 task, chain and effort. 1k uncached input + 1k output each: baseline ${baseline:.4}, smart {counts:?} ${cost:.4}"
        );
    }

    #[test]
    fn short_prompts_and_lookups() {
        for (text, task) in [
            ("Fix this Java NullPointerException", Coding),
            ("NullPointerException", Coding),
            ("Поправи грешката в кода", Coding),
            ("Защо кодът не работи?", Coding),
            ("Напиши функция на C++", Coding),
            ("C++ templates", Coding),
            ("Find the weather in Sofia", Research),
            ("latest Python release", Research),
            ("current Java version", Research),
        ] {
            let route = Route::select(text, Context::default(), FULL, false).unwrap();
            assert_eq!(route.task, task, "{text}");
            assert_ne!(route.effort(route.first()), Low, "{text}");
        }
    }

    #[test]
    fn recency_in_coding_tasks() {
        for (text, effort) in [
            ("Write SQL to select the latest row per user", Medium),
            ("Debug a Python deadlock in the current thread", High),
            ("Refactor the current function", Medium),
        ] {
            let route = Route::select(text, Context::default(), FULL, false).unwrap();
            assert_eq!(route.task, Coding, "{text}");
            assert_eq!(route.effort(route.first()), effort, "{text}");
        }
        assert_eq!(classify("А за вчера?", Some(Research)).0, Research);
        assert_eq!(classify("And for empty arrays?", Some(Coding)).0, Coding);
    }

    #[test]
    fn available_chains_are_finite_and_priced() {
        for mask in 0..8 {
            let offer = Offer {
                claude: mask & 1 != 0,
                moonshot: mask & 2 != 0,
                deepseek: mask & 4 != 0,
            };
            for case in cases() {
                for images in [false, true] {
                    let route = Route::select(
                        &case.prompt,
                        Context {
                            images,
                            ..Context::default()
                        },
                        offer,
                        false,
                    );
                    assert_eq!(route.is_some(), mask != 0);
                    if let Some(route) = route {
                        let mut next = Some(route.first());
                        for key in &route.chain {
                            assert_eq!(next, Some(key.as_str()));
                            assert!(match key.as_str() {
                                KIMI => offer.moonshot,
                                DEEPSEEK => offer.deepseek,
                                LIGHT | SONNET => offer.claude,
                                _ => false,
                            });
                            assert!(!images || models::profile(key).unwrap().image_input);
                            assert!(prices::cost(key, &Usage::default()).is_some());
                            next = route.next(key);
                        }
                        assert_eq!(next, None);
                    }
                }
            }
        }
    }

    #[test]
    fn overrides_and_long_output() {
        for text in ["hi", "prove", "Напиши есе", "weather", "debug"] {
            for (offer, key) in [
                (
                    Offer {
                        deepseek: true,
                        ..Offer::default()
                    },
                    DEEPSEEK,
                ),
                (
                    Offer {
                        moonshot: true,
                        ..Offer::default()
                    },
                    KIMI,
                ),
            ] {
                let route = Route::select(text, Context::default(), offer, false).unwrap();
                assert_eq!(route.first(), key);
                assert_eq!(route.reason == Reason::Fallback, route.requested != key);
            }
            let claude_only = Route::select(
                text,
                Context::default(),
                Offer {
                    claude: true,
                    ..Offer::default()
                },
                false,
            )
            .unwrap();
            assert_eq!(claude_only.first(), LIGHT);
        }
        let call = Route::select("prove", Context::default(), FULL, true).unwrap();
        assert_eq!(call.chain, [LIGHT, DEEPSEEK, KIMI, SONNET]);
        assert_eq!(call.tier, Tier::Voice);
        assert_eq!(call.effort, Low);
        let project = Route::select(
            "hi",
            Context {
                documents: true,
                ..Context::default()
            },
            FULL,
            false,
        )
        .unwrap();
        assert_eq!(project.task, Research);
        assert!(project.long);
        assert_eq!(project.first(), LIGHT);
        assert_eq!(project.tier, Tier::LongDoc);
        assert!(models::long_output_tokens(project.next(KIMI).unwrap()).is_some());
    }
}

#[cfg(test)]
mod smart_routing_tests {
    use super::*;

    const FULL: Offer = Offer {
        claude: true,
        deepseek: true,
        moonshot: true,
    };

    #[test]
    fn sonnet_5_6_is_the_ceiling_and_opus_is_never_routed() {
        assert_eq!(
            models::profile(SONNET).unwrap().provider_model,
            "claude-sonnet-5-6"
        );
        assert_eq!(
            models::profile(LIGHT).unwrap().provider_model,
            "claude-haiku-5-5"
        );
        let prompts = [
            "hi",
            "Напиши есе за зимата",
            "Обобщи темите за изпита",
            "prove the theorem",
            "Write SQL",
        ];
        for text in prompts {
            for call in [false, true] {
                for documents in [false, true] {
                    for images in [false, true] {
                        let route = Route::select(
                            text,
                            Context {
                                images,
                                documents,
                                ..Context::default()
                            },
                            FULL,
                            call,
                        )
                        .unwrap();
                        for key in route.chain() {
                            assert!(!key.contains("opus"), "{key} routed for {text}");
                            assert!(
                                [LIGHT, DEEPSEEK, KIMI, SONNET].contains(&key.as_str()),
                                "{key}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn long_doc_history_past_a_window_moves_to_a_larger_window() {
        // Every routed window is about a million tokens, so only a history past
        // Claude's 1,000,000 moves off it. Kimi and DeepSeek hold 1,048,576.
        let small = Route::select(
            "Обобщи темите за изпита",
            Context {
                history_tokens: 70_000,
                ..Context::default()
            },
            FULL,
            false,
        )
        .unwrap();
        assert_eq!(small.tier, Tier::LongDoc);
        assert_eq!(small.chain(), [DEEPSEEK, LIGHT, KIMI, SONNET]);

        let big = Route::select(
            "Обобщи темите за изпита",
            Context {
                history_tokens: 1_000_000,
                ..Context::default()
            },
            FULL,
            false,
        )
        .unwrap();
        assert_eq!(big.tier, Tier::LongDoc);
        assert_eq!(big.chain(), [DEEPSEEK, KIMI]);
        assert!(
            big.notes
                .iter()
                .any(|n| n.contains("claude-haiku-5.5 skipped"))
        );
        assert!(
            big.notes
                .iter()
                .any(|n| n.contains("claude-sonnet-5.6 skipped"))
        );

        let over = Route::select(
            "Обобщи темите за изпита",
            Context {
                history_tokens: 2_000_000,
                ..Context::default()
            },
            FULL,
            false,
        )
        .unwrap();
        assert!(!over.chain().is_empty());
        assert!(over.notes.iter().any(|n| n.contains("largest window")));
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;

    const FULL: Offer = Offer {
        claude: true,
        deepseek: true,
        moonshot: true,
    };

    #[test]
    fn an_open_breaker_moves_the_turn_to_the_next_provider() {
        let breaker = crate::breaker::Breaker::default();
        breaker.failure(crate::breaker::Provider::Anthropic);
        breaker.failure(crate::breaker::Provider::Anthropic);
        let mut route = Route::select(
            "Напиши есе за зимата",
            Context::default(),
            Offer {
                claude: true,
                deepseek: true,
                moonshot: true,
            },
            false,
        )
        .unwrap();
        route.apply_limits(&breaker, &[]);
        assert_eq!(route.chain(), [DEEPSEEK, KIMI]);
        assert!(route.notes.iter().any(|n| n.contains("breaker open")));
    }

    #[test]
    fn large_pasted_document_write_and_detail_lookup_use_the_long_doc_tier_with_deepseek_first() {
        let doc = Route::select(
            "Запиши всичките 12 теми, които ти пратих, в един документ до разговора, с пълния текст на всяка тема, дума по дума.",
            Context {
                history_tokens: 75_808,
                ..Context::default()
            },
            FULL,
            false,
        )
        .unwrap();
        assert_eq!(doc.tier, Tier::LongDoc);
        assert_eq!(doc.first(), DEEPSEEK);

        let detail = Route::select(
            "Каква беше равновесната цена и равновесното количество домати в примера на д-р Борислав Кантарджиев от тема 1?",
            Context {
                history_tokens: 80_000,
                ..Context::default()
            },
            FULL,
            false,
        )
        .unwrap();
        assert_eq!(detail.tier, Tier::LongDoc);
        assert_eq!(detail.first(), DEEPSEEK);

        let short = Route::select("hi", Context::default(), FULL, false).unwrap();
        assert_eq!(short.tier, Tier::Light);
        assert_eq!(short.first(), LIGHT);
    }
}
