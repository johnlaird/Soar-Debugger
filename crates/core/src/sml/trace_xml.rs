//! Turns Soar's XML trace into trace items.
//!
//! The kernel sends one `<trace>` element per event, holding elements such
//! as `<phase name="propose">`, `<operator current_operator_id="O1" ...>`,
//! `<firing_production><production prodname="..."/></firing_production>`,
//! `<adding_wme><wme .../></adding_wme>` and `<rhs_write string="..."/>`.

use super::xml::Element;
use crate::trace::{TraceItem, TraceKind, WmeRef};

/// Parses the children of a `<trace>` element.
pub fn parse_trace(trace: &Element) -> Vec<TraceItem> {
    let mut items = Vec::new();
    for el in &trace.children {
        if let Some(item) = parse_element(el) {
            items.push(item);
        }
    }
    items
}

fn depth_from_stack_level(el: &Element) -> u32 {
    el.attr("stack_level")
        .and_then(|s| s.parse::<u32>().ok())
        .map_or(1, |l| l + 1)
}

fn decision_count(el: &Element) -> u64 {
    el.attr("decision_cycle_count")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

fn phase_title(name: &str) -> &str {
    match name {
        "input" => "Input",
        "propose" => "Propose",
        "decision" => "Decision",
        "apply" => "Application",
        "output" => "Output",
        "pref" | "preference" => "Preference",
        "wm" | "working memory" => "Working Memory",
        other => other,
    }
}

fn parse_element(el: &Element) -> Option<TraceItem> {
    use TraceKind as K;
    let item = match el.name.as_str() {
        "phase" => {
            if el.attr("status") == Some("end") {
                return None;
            }
            let name = el.attr("name").unwrap_or("?");
            TraceItem::new(K::Phase, format!("--- {} Phase ---", phase_title(name)))
        }
        "subphase" => {
            let firing = el.attr("firing_type").unwrap_or("");
            let level = el.attr("level_num").and_then(|l| l.parse::<u32>().ok());
            let text = match (el.attr("name"), level) {
                (Some("firingprods"), Some(level)) => {
                    format!("--- Firing Productions ({firing}) For State At Depth {level} ---")
                }
                (Some("firingprods"), None) => format!("--- Firing Productions ({firing}) ---"),
                (Some("changingwm"), _) => format!("--- Change Working Memory ({firing}) ---"),
                (name, _) => format!("--- {} ---", name.unwrap_or("subphase")),
            };
            TraceItem {
                depth: level,
                ..TraceItem::new(K::Subphase, text)
            }
        }
        "firing_production" | "retracting_production" => {
            let rule = el
                .child("production")
                .and_then(|p| p.attr("prodname"))
                .unwrap_or("?");
            TraceItem::firing(rule, el.name == "retracting_production")
        }
        "operator" => TraceItem::operator(
            decision_count(el),
            depth_from_stack_level(el),
            el.attr("current_operator_id").unwrap_or("?"),
            el.attr("name").unwrap_or(""),
        ),
        "state" => {
            let impasse = format!(
                "{} {}",
                el.attr("impasse_object").unwrap_or(""),
                el.attr("impasse_type").unwrap_or("")
            );
            TraceItem::state(
                decision_count(el),
                depth_from_stack_level(el),
                el.attr("current_state_id").unwrap_or("?"),
                impasse.trim(),
            )
        }
        "adding_wme" | "removing_wme" => {
            let wme = el.child("wme")?;
            let w = wme_ref(wme);
            let (kind, arrow) = if el.name == "adding_wme" {
                (K::WmeAdd, "=>WM")
            } else {
                (K::WmeRemove, "<=WM")
            };
            let plus = if w.acceptable { " +" } else { "" };
            TraceItem {
                wme: Some(w.clone()),
                ..TraceItem::new(
                    kind,
                    format!(
                        "{arrow}: ({}: {} ^{} {}{plus})",
                        w.timetag, w.id, w.attr, w.value
                    ),
                )
            }
        }
        "preference" => {
            let pref = el.attr("pref_type").unwrap_or("");
            let referent = el
                .attr("referent")
                .map(|r| format!(" {r}"))
                .unwrap_or_default();
            let support = if el.attr("o_supported") == Some("true") {
                " :O"
            } else {
                ""
            };
            TraceItem::new(
                K::Preference,
                format!(
                    "({} ^{} {} {pref}{referent}){support}",
                    el.attr("id").unwrap_or("?"),
                    el.attr("attr").unwrap_or("?"),
                    el.attr("value").unwrap_or("?"),
                ),
            )
        }
        "rhs_write" => {
            let text = el.attr("string").unwrap_or(&el.text);
            let text = text.trim_matches(|c| c == '\n' || c == '\r');
            if text.is_empty() {
                return None;
            }
            TraceItem::new(K::Print, text)
        }
        "message" | "warning" | "error" | "verbose" => {
            let kind = match el.name.as_str() {
                "warning" => K::Warning,
                "error" => K::Error,
                _ => K::Message,
            };
            let text = el.attr("string").unwrap_or(&el.text).trim();
            if text.is_empty() {
                return None;
            }
            TraceItem::new(kind, text)
        }
        "actionsidemarker" => return None,
        // A WME on its own, as in the GDS messages that follow a state removal.
        "wme" => {
            let w = wme_ref(el);
            let plus = if w.acceptable { " +" } else { "" };
            TraceItem {
                wme: Some(w.clone()),
                ..TraceItem::new(
                    K::Message,
                    format!("({}: {} ^{} {}{plus})", w.timetag, w.id, w.attr, w.value),
                )
            }
        }
        "learning" => TraceItem::new(K::Learning, generic_text(el)),
        _ => TraceItem::new(K::Message, generic_text(el)),
    };
    Some(item)
}

fn wme_ref(wme: &Element) -> WmeRef {
    WmeRef {
        timetag: wme.attr("tag").and_then(|t| t.parse().ok()).unwrap_or(0),
        id: wme.attr("id").unwrap_or("?").to_owned(),
        attr: wme.attr("attr").unwrap_or("?").to_owned(),
        value: wme.attr("value").unwrap_or("?").to_owned(),
        acceptable: wme.attr("preference") == Some("+"),
    }
}

/// A readable line for an element the parser does not know: its name, its
/// attributes and any text, with children flattened.
fn generic_text(el: &Element) -> String {
    let mut parts = vec![el.name.clone()];
    for (k, v) in &el.attrs {
        parts.push(format!("{k}={v}"));
    }
    for c in &el.children {
        if let Some(name) = c.attr("prodname").or_else(|| c.attr("name")) {
            parts.push(name.to_owned());
        } else {
            parts.push(generic_text(c));
        }
    }
    let text = el.text.trim();
    if !text.is_empty() {
        parts.push(text.to_owned());
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Recorded from Soar 9.6 (water-jug-lookahead at watch 5), abridged.
    const TRACE: &str = r#"<trace><phase name="input"></phase><phase name="input" status="end"></phase><phase name="propose"></phase><subphase firing_type="IE" level_num="1" name="firingprods"></subphase><firing_production><production prodname="water-jug*propose*initialize-water-jug-look-ahead"></production></firing_production><preference attr="operator" id="S1" pref_type="+" value="O1"></preference><subphase firing_type="IE" name="changingwm"></subphase><adding_wme><wme attr="operator" id="S1" preference="+" tag="16" valtype="id" value="O1"></wme></adding_wme><phase name="propose" status="end"></phase><phase name="decision"></phase><operator current_operator_id="O1" decision_cycle_count="1" name="initialize-water-jug-look-ahead" stack_level="0"></operator><retracting_production><production prodname="water-jug*elaborate*empty"></production></retracting_production><actionsidemarker></actionsidemarker><preference attr="contents" id="K1" o_supported="true" pref_type="+" value="1"></preference><removing_wme><wme attr="jug" id="C12" tag="220" valtype="id" value="N2"></wme></removing_wme><state current_state_id="S2" decision_cycle_count="2" impasse_object="operator" impasse_type="tie" stack_level="1"></state><rhs_write string="
hello from write"></rhs_write><message string="Interrupt received."></message><wme attr="name" id="O11" tag="173" valtype="string" value="evaluate-operator"></wme></trace>"#;

    #[test]
    fn parses_a_recorded_trace() {
        let el = Element::parse(TRACE).unwrap();
        let items = parse_trace(&el);
        let lines: Vec<(TraceKind, &str)> =
            items.iter().map(|i| (i.kind(), i.text.as_str())).collect();
        use TraceKind as K;
        assert_eq!(
            lines,
            vec![
                (K::Phase, "--- Input Phase ---"),
                (K::Phase, "--- Propose Phase ---"),
                (
                    K::Subphase,
                    "--- Firing Productions (IE) For State At Depth 1 ---"
                ),
                (
                    K::Firing,
                    "Firing water-jug*propose*initialize-water-jug-look-ahead"
                ),
                (K::Preference, "(S1 ^operator O1 +)"),
                (K::Subphase, "--- Change Working Memory (IE) ---"),
                (K::WmeAdd, "=>WM: (16: S1 ^operator O1 +)"),
                (K::Phase, "--- Decision Phase ---"),
                (K::Decision, "O: O1 (initialize-water-jug-look-ahead)"),
                (K::Retraction, "Retracting water-jug*elaborate*empty"),
                (K::Preference, "(K1 ^contents 1 +) :O"),
                (K::WmeRemove, "<=WM: (220: C12 ^jug N2)"),
                (K::State, "==>S: S2 (operator tie)"),
                (K::Print, "hello from write"),
                (K::Message, "Interrupt received."),
                (K::Message, "(173: O11 ^name evaluate-operator)"),
            ]
        );
        let op = &items[8];
        assert_eq!((op.decision, op.depth), (Some(1), Some(1)));
        assert_eq!(
            op.operator.as_ref().unwrap().name,
            "initialize-water-jug-look-ahead"
        );
        let state = &items[12];
        assert_eq!((state.decision, state.depth), (Some(2), Some(2)));
        assert!(!state.operator_no_change);
        assert_eq!(
            items[3].rule.as_deref(),
            Some("water-jug*propose*initialize-water-jug-look-ahead")
        );
        assert_eq!(items[11].wme.as_ref().unwrap().timetag, 220);
    }

    #[test]
    fn unknown_elements_become_messages() {
        let el = Element::parse(
            r#"<trace><candidate name="O3" type="sum" value="0.5"></candidate></trace>"#,
        )
        .unwrap();
        let items = parse_trace(&el);
        assert_eq!(items[0].text, "candidate name=O3 type=sum value=0.5");
    }
}
