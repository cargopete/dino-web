//! A recommendation controls effort within the selected level. Only the picker
//! or a saved pin can authorize an Ultra model.
use crate::models::{
    self, BACKUP, CLAUDE, DEEPSEEK, DEFAULT, KIMI, KIMI_ULTRA, LIGHT, Level, Offer,
};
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

fn classify(text: &str, previous: Option<Task>) -> (Task, Level) {
    let lower = text.to_lowercase();
    let words: Vec<_> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has = |list: &str| list.split_whitespace().any(|w| words.contains(&w));
    let short = words.len() <= 45;
    if has("live today tomorrow news weather днес утре новини актуални прогноза")
    {
        return (Research, Level::Normal);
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
        return (Research, Level::Normal);
    }
    if coding_topic || coding_task {
        let complex =
            has("race concurrency deadlock concurrent транзакция паралелно конкурентност");
        return (Coding, if complex { Level::Ultra } else { Level::Normal });
    }
    if has(
        "proof prove derive probability conditional optimization tradeoffs architecture logic логика доказателство докажи вероятност минимум минимума уравнение оптимизация архитектура",
    ) || lower.contains("долна граница")
        || lower.contains("step by step")
    {
        return (HardReasoning, Level::Ultra);
    }
    if lower.matches('%').count() >= 2 || has("calculate изчисли пресметни") {
        return (HardReasoning, Level::Normal);
    }
    if has(
        "search sources reviews research compare official prices citations потърси търси източници източниците форума форум цени сравни проучи",
    ) || lower.contains("://")
    {
        return (Research, Level::Normal);
    }
    if has(
        "report essay article story compose table proposal speech доклад отчет есе статия разказ таблица реч разкажи файл",
    ) {
        return (WritingReports, Level::Normal);
    }
    if has(
        "email draft rewrite proofreading редакция правопис proofread friendlier edit имейл редактирай коригирай пренапиши писмо преведи",
    ) {
        return (
            WritingReports,
            if short && !has("long detailed подробен дълъг") {
                Level::Light
            } else {
                Level::Normal
            },
        );
    }
    if has("write напиши състави") || !short {
        return (WritingReports, Level::Normal);
    }
    if words.len() <= 12
        && matches!(
            words.as_slice(),
            ["and" | "а" | "ами", ..] | ["what" | "how", "about", ..]
        )
        && let Some(task) = previous.filter(|task| *task != QuickQa)
    {
        return (task, Level::Normal);
    }
    (QuickQa, Level::Light)
}

pub struct Route {
    pub task: Task,
    pub requested: String,
    pub reason: Reason,
    recommended: Level,
    chain: Vec<String>,
    pub long: bool,
    fast: bool,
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
pub struct Context<'a> {
    pub explicit: Option<&'a str>,
    pub previous: Option<Task>,
    pub images: bool,
    pub documents: bool,
    pub research: bool,
}

impl Route {
    pub fn select(
        text: &str,
        context: Context<'_>,
        offer: Offer,
        selected: &str,
        pin: Option<&str>,
        call: bool,
    ) -> Option<Self> {
        let (mut task, mut recommended) = classify(text, context.previous);
        if context.research || (context.documents && task == QuickQa) {
            (task, recommended) = (Research, Level::Normal);
        } else if context.documents && recommended == Level::Light {
            recommended = Level::Normal;
        }
        let explicit = context.explicit.filter(|_| !call);
        let pin = explicit.or(pin);
        let picked = pin.unwrap_or(selected);
        let light = models::is_light(picked);
        let ultra = matches!(picked, CLAUDE | KIMI_ULTRA);
        let order: &[&str] = if call {
            &[
                models::call(offer, selected),
                DEEPSEEK,
                LIGHT,
                DEFAULT,
                KIMI,
            ]
        } else if light {
            &[picked, LIGHT, DEEPSEEK, DEFAULT]
        } else if ultra && matches!(task, QuickQa | WritingReports) {
            &[picked, BACKUP, DEFAULT, DEEPSEEK, KIMI_ULTRA]
        } else if ultra {
            &[picked, BACKUP, KIMI_ULTRA, DEFAULT, DEEPSEEK]
        } else if selected != KIMI && selected != DEFAULT {
            // An operator-selected plan model may lack vision.
            &[selected, BACKUP, DEFAULT, DEEPSEEK, KIMI]
        } else if selected == DEFAULT
            && offer.qwen
            && !offer.moonshot
            && matches!(task, QuickQa | Research)
        {
            &[DEFAULT, BACKUP, DEEPSEEK]
        } else if recommended == Level::Light {
            &[LIGHT, DEEPSEEK, DEFAULT, KIMI]
        } else {
            match task {
                HardReasoning => &[KIMI, BACKUP, DEFAULT, DEEPSEEK],
                Coding => &[BACKUP, KIMI, DEFAULT, DEEPSEEK],
                Research | WritingReports | QuickQa => &[BACKUP, DEFAULT, KIMI, DEEPSEEK],
            }
        };
        let mut chain = Vec::new();
        for key in pin
            .into_iter()
            .filter(|_| !call)
            .chain(order.iter().copied())
        {
            if models::routable(key, offer)
                && models::profile(key).is_some_and(|p| !context.images || p.image_input)
                && !chain.iter().any(|k| k == key)
            {
                chain.push(key.to_owned());
            }
        }
        if chain.is_empty() || explicit.is_some_and(|key| chain[0] != key) {
            return None;
        }
        Some(Self {
            task,
            requested: picked.to_owned(),
            reason: if explicit.is_some() {
                Reason::Explicit
            } else if call || pin.is_some() || context.research {
                Reason::Override
            } else {
                Reason::Automatic
            },
            recommended,
            chain,
            long: !call && (context.documents || task == WritingReports),
            fast: call || light,
        })
    }

    pub fn first(&self) -> &str {
        &self.chain[0]
    }

    pub fn next(&self, current: &str) -> Option<&str> {
        let index = self.chain.iter().position(|key| key == current)?;
        self.chain.get(index + 1).map(String::as_str)
    }

    pub fn effort(&self, model: &str) -> ReasoningEffort {
        if self.fast || models::is_light(model) || matches!(self.task, QuickQa | WritingReports) {
            Low
        } else if self.recommended == Level::Ultra {
            High
        } else {
            Medium
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{prices, trace::Usage};
    use std::collections::BTreeMap;

    const FULL: Offer = Offer {
        claude: true,
        qwen: true,
        moonshot: true,
        deepseek: true,
    };

    #[derive(Deserialize)]
    struct Case {
        id: String,
        bucket: Task,
        prompt: String,
        expected_tier: String,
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
            let route =
                Route::select(&case.prompt, Context::default(), FULL, KIMI, None, false).unwrap();
            assert_eq!(route.task, case.bucket, "{}", case.id);
            assert_eq!(
                format!("{:?}", route.recommended),
                case.expected_tier,
                "{}",
                case.id
            );
            let expected_model = match (case.bucket, case.expected_tier.as_str()) {
                (_, "Light") => LIGHT,
                (HardReasoning, _) => KIMI,
                _ => BACKUP,
            };
            assert_eq!(route.first(), expected_model, "{}", case.id);
            let expected = match (case.bucket, case.expected_tier.as_str()) {
                (WritingReports, _) | (_, "Light") => Low,
                (_, "Ultra") => High,
                _ => Medium,
            };
            assert_eq!(route.effort(route.first()), expected, "{}", case.id);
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
            println!(
                "{bucket} {total}/{total} baseline {total} {} vs router {models:?}",
                models::KIMI_HIGHSPEED
            );
        }
        println!(
            "25/25 task, tier, model and effort. 1k uncached input + 1k output each: baseline 25 {} ${:.4}, Normal {counts:?} ${cost:.4}",
            models::KIMI_HIGHSPEED,
            25.0 * prices::cost(KIMI, &usage).unwrap().usd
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
            let route = Route::select(text, Context::default(), FULL, KIMI, None, false).unwrap();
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
            let route = Route::select(text, Context::default(), FULL, KIMI, None, false).unwrap();
            assert_eq!(route.task, Coding, "{text}");
            assert_eq!(route.effort(route.first()), effort, "{text}");
        }
        assert_eq!(classify("А за вчера?", Some(Research)).0, Research);
        assert_eq!(classify("And for empty arrays?", Some(Coding)).0, Coding);
    }

    #[test]
    fn available_chains_are_finite_and_priced() {
        for mask in 0..16 {
            let offer = Offer {
                claude: mask & 1 != 0,
                qwen: mask & 2 != 0,
                moonshot: mask & 4 != 0,
                deepseek: mask & 8 != 0,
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
                        KIMI,
                        None,
                        false,
                    );
                    assert_eq!(route.is_some(), mask != 0);
                    if let Some(route) = route {
                        let mut next = Some(route.first());
                        for key in &route.chain {
                            assert_eq!(next, Some(key.as_str()));
                            assert!(match key.as_str() {
                                KIMI => offer.moonshot,
                                LIGHT | BACKUP => offer.claude,
                                DEFAULT => offer.qwen,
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
        let pick = |text, selected, pin, call| {
            Route::select(text, Context::default(), FULL, selected, pin, call).unwrap()
        };
        let light = pick("prove", LIGHT, None, false);
        assert_eq!(light.chain, [LIGHT, DEEPSEEK, DEFAULT]);
        assert_eq!(light.effort(LIGHT), Low);
        assert_eq!(pick("hi", KIMI, Some(KIMI), false).first(), KIMI);
        assert_eq!(pick("prove", CLAUDE, Some(KIMI), true).first(), BACKUP);
        for text in ["hi", "напиши есе"] {
            let ultra = pick(text, CLAUDE, None, false);
            assert_eq!(ultra.first(), CLAUDE);
            assert_eq!(ultra.effort(CLAUDE), Low);
        }
        let project = Route::select(
            "hi",
            Context {
                documents: true,
                ..Context::default()
            },
            FULL,
            KIMI,
            None,
            false,
        )
        .unwrap();
        assert_eq!(project.task, Research);
        assert!(project.long);
        assert!(models::long_output_tokens(project.first()).is_some());
    }
}
