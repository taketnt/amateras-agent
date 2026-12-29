//! An idle suggestion belongs only to the settled turn that requested it.
use super::session_events::SessionEvents;
use serde_json::{json, Value};
#[derive(Clone, PartialEq, Eq)]
pub struct Anchor {
    session: String,
    epoch: String,
    generation: u64,
    turn: String,
}
pub fn offer_after_idle(
    events: &SessionEvents,
    session: &str,
    settled_generation: Option<u64>,
    has_transports: bool,
) -> Option<Anchor> {
    if !has_transports {
        return None;
    }
    let generation = settled_generation?;
    Some(Anchor {
        session: session.into(),
        epoch: events.watermark().0.into(),
        generation,
        turn: events.turn_wire_id(generation)?.into(),
    })
}
pub fn retire_or_offer_at_idle(
    retire: impl FnOnce() -> bool,
    offer: impl FnOnce() -> Option<Anchor>,
) -> Option<Anchor> {
    if retire() {
        None
    } else {
        offer()
    }
}
pub fn publish_suggestion(
    events: &mut SessionEvents,
    session: &str,
    settled_generation: Option<u64>,
    anchor: &Anchor,
    text: &str,
    execution: &Value,
    note_published: impl FnOnce(&str),
) -> bool {
    if text.is_empty()
        || offer_after_idle(events, session, settled_generation, true).as_ref() != Some(anchor)
    {
        return false;
    }
    if events
        .publish(
            session,
            &json!({"text":text,"turn_id":anchor.turn}),
            "prompt.suggestion",
            execution,
        )
        .is_err()
    {
        return false;
    }
    note_published(text);
    true
}
