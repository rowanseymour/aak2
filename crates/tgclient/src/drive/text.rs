//! Replies as lines of text, for a model to read: far fewer words than the
//! same in JSON, a line a thing so two compare line by line. The player's
//! own things come in full every time, so their ids outlast a long match
//! being cut down to fit; others' things, and the buttons, only once
//! they've changed since the last reply, unless a full look is asked for.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// What the last reply showed, to leave out of the next what hasn't changed.
#[derive(Default)]
pub(super) struct Shown {
    /// Others' things, by id, as their lines said them.
    others: BTreeMap<u64, String>,
    /// The player's own, by id.
    mine: BTreeSet<u64>,
    buttons: Vec<String>,
}

/// A look's lines, with what the screen said before them; all of it if
/// `full`, and otherwise leaving out what `shown` showed last.
pub(super) fn look(seen: &Value, heard: &[Value], shown: &mut Shown, full: bool) -> Vec<String> {
    let mut lines: Vec<String> = heard.iter().map(said).collect();
    let time = number(&seen["time"]);
    let paused = if seen["paused"] == true {
        "paused"
    } else {
        "playing"
    };
    lines.push(format!("time {time:.1} {paused}"));
    if let Some(camera) = seen.get("camera").filter(|c| c.is_object()) {
        let [x, y] = place(&camera["at"]);
        let panning = if camera["panning"] == true {
            ", panning"
        } else {
            ""
        };
        lines.push(format!(
            "camera {x:.0} {y:.0} zoom {:.2}{panning}",
            number(&camera["zoom"])
        ));
    }
    let resources = &seen["resources"];
    lines.push(economy("money", resources));
    if let Some(experience) = resources["experience"].as_f64() {
        lines.push(format!("experience {experience:.0}"));
    }
    if resources["after"].is_object() {
        lines.push(economy("after", &resources["after"]));
    }
    for o in list(&seen["objectives"]) {
        let secondary = if o["secondary"] == true {
            " secondary"
        } else {
            ""
        };
        lines.push(format!(
            "objective {} {}{secondary}: {}",
            text(&o["name"]),
            text(&o["standing"]),
            text(&o["text"])
        ));
    }
    let selected: Vec<String> = list(&seen["selected"]).map(|id| id.to_string()).collect();
    if !selected.is_empty() {
        lines.push(format!("selected {}", selected.join(" ")));
    }
    if seen["aiming"] == true {
        lines.push("aiming: a left click on the map gives what's being aimed".into());
    }
    if seen["tip"].is_object() {
        lines.push(format!("tip {}", tip(&seen["tip"])));
    }
    let buttons: Vec<String> = list(&seen["buttons"]).map(button).collect();
    if full || buttons != shown.buttons {
        lines.extend(buttons.iter().cloned());
    } else {
        lines.push(format!("buttons unchanged, {}", buttons.len()));
    }
    shown.buttons = buttons;
    let mut others = BTreeMap::new();
    let mut mine = BTreeSet::new();
    let mut unchanged = 0;
    for t in list(&seen["things"]) {
        let id = t["id"].as_u64().unwrap_or_default();
        let line = thing(t);
        if t["section"] == "mine" {
            mine.insert(id);
            lines.push(line);
            continue;
        }
        if full || shown.others.get(&id) != Some(&line) {
            lines.push(line.clone());
        } else {
            unchanged += 1;
        }
        others.insert(id, line);
    }
    let gone: Vec<String> = (shown.mine.iter().chain(shown.others.keys()))
        .filter(|id| !mine.contains(id) && !others.contains_key(id))
        .map(u64::to_string)
        .collect();
    if !full && !gone.is_empty() {
        lines.push(format!("gone {}", gone.join(" ")));
    }
    if unchanged > 0 {
        lines.push(format!("unchanged {unchanged} others"));
    }
    shown.others = others;
    shown.mine = mine;
    lines
}

/// A turn's lines: each order's result, how far play went and why it
/// stopped, then the look.
pub(super) fn turn(replied: &Value, shown: &mut Shown) -> Vec<String> {
    let mut lines = Vec::new();
    for (n, given) in list(&replied["orders"]).enumerate() {
        let order = text(&given["order"]);
        let n = n + 1;
        match given.get("refused") {
            Some(refused) => lines.push(format!("{n} refused {order}: {}", refusal(refused))),
            None => {
                let ok = answer(&given["ok"]);
                let ok = if ok.is_empty() { ok } else { format!(": {ok}") };
                lines.push(format!("{n} ok {order}{ok}"));
            }
        }
    }
    let played = &replied["played"];
    if let Some(refused) = played.get("refused") {
        lines.push(format!("play on refused: {}", refusal(refused)));
    } else if played.is_object() {
        let why: Vec<String> = list(&played["stopped"])
            .map(|s| match s["thing"].as_u64() {
                Some(id) => format!("{} {id}", text(&s["why"])),
                None => text(&s["why"]),
            })
            .collect();
        lines.push(format!(
            "played {:.1} to {:.1}, stopped: {}",
            number(&played["from"]),
            number(&played["to"]),
            why.join(", ")
        ));
    }
    let heard: Vec<Value> = list(&replied["heard"]).cloned().collect();
    match replied.get("look") {
        Some(seen) if seen.is_object() => lines.extend(look(seen, &heard, shown, false)),
        _ => lines.extend(heard.iter().map(said)),
    }
    lines
}

/// What the screen said, as a line.
fn said(heard: &Value) -> String {
    let at = number(&heard["at"]);
    match heard["event"].as_str() {
        Some("message") => {
            let about = heard["about"]
                .as_u64()
                .map(|id| format!(" about {id}"))
                .unwrap_or_default();
            format!(
                "said {at:.1} message {}{about}: {}",
                text(&heard["kind"]),
                text(&heard["text"])
            )
        }
        Some("objective") => format!(
            "said {at:.1} objective {} {}: {}",
            text(&heard["name"]),
            text(&heard["standing"]),
            text(&heard["text"])
        ),
        Some(event) => format!("said {at:.1} {event}: {}", text(&heard["text"])),
        None => format!("said {heard}"),
    }
}

fn thing(t: &Value) -> String {
    let [x, y] = place(&t["at"]);
    let mut line = format!(
        "{} {} {} {}",
        text(&t["section"]),
        text(&t["kind"]),
        text(&t["template"]),
        t["id"]
    );
    if t["section"] != "mine" {
        line += &format!(" of kingdom {}", t["kingdom"]);
    }
    line += &format!(" at {x:.0} {y:.0}");
    if let Some(units) = t["units"].as_u64() {
        line += &format!(", {units} units");
    }
    line += &format!(", health {:.0}%", number(&t["health"]) * 100.0);
    if t["moving"] == true {
        line += ", moving";
    }
    if let Some(seen) = t["last_seen"].as_f64() {
        line += &format!(", last seen {seen:.0}");
    }
    if let Some(relation) = t["relation"].as_str() {
        line += &format!(", {relation}");
    }
    line
}

fn button(b: &Value) -> String {
    let mut line = format!("button {}", text(&b["id"]));
    if b["chosen"] == true {
        line += ", chosen";
    }
    if let Some(why) = b["dimmed"].as_str() {
        line += &format!(", dimmed: {why}");
    }
    line
}

fn economy(name: &str, economy: &Value) -> String {
    let mut line = format!("{name} {:.0}", number(&economy["money"]));
    for net in list(&economy["net"]) {
        line += &format!(
            ", {} {:+.0} a minute",
            text(&net["resource"]),
            number(&net["per_minute"])
        );
    }
    line
}

fn tip(tip: &Value) -> String {
    let mut parts = vec![text(&tip["title"])];
    parts.extend(tip["help"].as_str().map(String::from));
    parts.extend(list(&tip["rows"]).map(text));
    parts.extend(list(&tip["notes"]).map(text));
    parts.extend(tip["why"].as_str().map(|why| format!("can't: {why}")));
    parts.join("; ")
}

/// A refusal as words: its kind, then the rest.
fn refusal(refused: &Value) -> String {
    let kind = text(&refused["error"]);
    let mut rest = refused.as_object().cloned().unwrap_or_default();
    rest.remove("error");
    match rest.remove("why") {
        Some(why) if rest.is_empty() => format!("{kind}: {}", text(&why)),
        Some(why) => format!("{kind}: {} {}", text(&why), Value::Object(rest)),
        None if rest.is_empty() => kind,
        None => format!("{kind} {}", Value::Object(rest)),
    }
}

/// An order's answer as words: ids as a list, tooltips a line each.
fn answer(ok: &Value) -> String {
    match ok {
        Value::Null => String::new(),
        Value::Array(items)
            if items.iter().all(|i| i.get("tip").is_some()) && !items.is_empty() =>
        {
            let tips = items.iter().map(|i| match i["tip"].is_object() {
                true => format!("{}: {}", text(&i["button"]), tip(&i["tip"])),
                false => format!("{}: no tooltip", text(&i["button"])),
            });
            tips.collect::<Vec<_>>().join(" | ")
        }
        Value::Array(items) => items
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(" "),
        other => text(other),
    }
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn number(value: &Value) -> f64 {
    value.as_f64().unwrap_or_default()
}

fn place(value: &Value) -> [f64; 2] {
    [number(&value[0]), number(&value[1])]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn seen(things: Value) -> Value {
        json!({"time": 28.06, "paused": true, "kingdom": 1,
               "camera": {"at": [52.0, 376.0], "zoom": 0.5, "panning": false},
               "resources": {"money": 80.0, "net": [{"resource": "money", "per_minute": 10.0}]},
               "objectives": [{"name": "take", "standing": "active", "text": "Take the bunker"}],
               "selected": [13402], "buttons": [{"id": "action.recruit"},
                   {"id": "action.pack", "dimmed": "Cannot pack"}],
               "things": things})
    }

    fn rifle(health: f64) -> Value {
        json!({"section": "mine", "kind": "organization", "template": "usa_rifle", "id": 13402,
               "kingdom": 1, "at": [44.2, 151.9], "units": 5, "health": health, "moving": false})
    }

    fn enemy(moving: bool) -> Value {
        json!({"section": "seen", "kind": "organization", "template": "ger_inf", "id": 1501,
               "kingdom": 2, "at": [44.0, 150.0], "units": 3, "health": 1.0, "moving": moving,
               "relation": "enemy"})
    }

    #[test]
    fn a_look_is_a_line_a_thing() {
        let mut shown = Shown::default();
        let heard = [
            json!({"event": "message", "at": 22.5, "kind": "tutorial", "about": 13402,
                            "text": "Move out"}),
        ];
        let lines = look(
            &seen(json!([rifle(0.62), enemy(false)])),
            &heard,
            &mut shown,
            true,
        );
        assert_eq!(
            lines,
            [
                "said 22.5 message tutorial about 13402: Move out",
                "time 28.1 paused",
                "camera 52 376 zoom 0.50",
                "money 80, money +10 a minute",
                "objective take active: Take the bunker",
                "selected 13402",
                "button action.recruit",
                "button action.pack, dimmed: Cannot pack",
                "mine organization usa_rifle 13402 at 44 152, 5 units, health 62%",
                "seen organization ger_inf 1501 of kingdom 2 at 44 150, 3 units, health 100%, enemy",
            ]
        );
    }

    #[test]
    fn a_later_look_leaves_out_others_unchanged_but_never_the_players_own() {
        let mut shown = Shown::default();
        look(
            &seen(json!([rifle(1.0), enemy(false)])),
            &[],
            &mut shown,
            true,
        );
        let lines = look(
            &seen(json!([rifle(1.0), enemy(false)])),
            &[],
            &mut shown,
            false,
        );
        assert!(lines.contains(&"buttons unchanged, 2".into()), "{lines:?}");
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("mine organization usa_rifle 13402"))
        );
        assert!(lines.contains(&"unchanged 1 others".into()));
        let lines = look(&seen(json!([enemy(true)])), &[], &mut shown, false);
        assert!(
            lines.iter().any(|l| l.ends_with("moving, enemy")),
            "{lines:?}"
        );
        assert!(lines.contains(&"gone 13402".into()), "{lines:?}");
    }

    #[test]
    fn a_turn_says_each_orders_result_and_why_play_stopped() {
        let replied = json!({
            "orders": [
                {"order": "move", "ok": [13399]},
                {"order": "recruit", "refused": {"error": "dimmed",
                    "button": "action.recruit.usa-truck-supply", "why": "Need 150"}},
            ],
            "played": {"from": 10.31, "to": 28.06,
                       "stopped": [{"why": "attacked", "thing": 13402}, {"why": "said"}]},
            "heard": [],
        });
        let lines = turn(&replied, &mut Shown::default());
        assert_eq!(
            lines,
            [
                "1 ok move: 13399",
                r#"2 refused recruit: dimmed: Need 150 {"button":"action.recruit.usa-truck-supply"}"#,
                "played 10.3 to 28.1, stopped: attacked 13402, said",
            ]
        );
    }
}
