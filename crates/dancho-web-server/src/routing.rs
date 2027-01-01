//! Classify each turn independently of legacy request fields and saved pins.
use crate::models::{self, DEEPSEEK, KIMI, Offer};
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

pub struct Route {
    pub task: Task,
    pub requested: String,
    pub reason: Reason,
    effort: ReasoningEffort,
    chain: Vec<String>,
    pub long: bool,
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
}

impl Route {
    pub fn select(text: &str, context: Context, offer: Offer, call: bool) -> Option<Self> {
        let (mut task, mut effort) = classify(text, context.previous);
        if context.research || (context.documents && task == QuickQa) {
            (task, effort) = (Research, Medium);
        }
        let order: &[&str] = if call {
            effort = Low;
            &[DEEPSEEK, KIMI]
        } else if task == QuickQa {
            &[DEEPSEEK, KIMI]
        } else {
            &[KIMI, DEEPSEEK]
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
        Some(Self {
            task,
            requested: order[0].to_owned(),
            reason,
            effort,
            chain,
            long: !call && (context.documents || task == WritingReports),
        })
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
                route.chain,
                [case.expected_model, case.fallback],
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
                    assert_eq!(route.is_some(), mask & 6 != 0);
                    if let Some(route) = route {
                        let mut next = Some(route.first());
                        for key in &route.chain {
                            assert_eq!(next, Some(key.as_str()));
                            assert!(match key.as_str() {
                                KIMI => offer.moonshot,
                                DEEPSEEK => offer.deepseek,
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
            assert!(
                Route::select(
                    text,
                    Context::default(),
                    Offer {
                        claude: true,
                        ..Offer::default()
                    },
                    false
                )
                .is_none()
            );
        }
        let call = Route::select("prove", Context::default(), FULL, true).unwrap();
        assert_eq!(call.chain, [DEEPSEEK, KIMI]);
        assert_eq!(call.reason, Reason::Override);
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
        assert_eq!(project.first(), KIMI);
        assert!(models::long_output_tokens(project.next(KIMI).unwrap()).is_some());
    }
}
