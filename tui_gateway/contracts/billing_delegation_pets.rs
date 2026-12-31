pub mod wire {
    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    wire_type!(
        DelegationPauseParams,
        Object(
            &[
                optional("profile", &Union(&[Text, Null])),
                optional("paused", &Boolean)
            ],
            false
        )
    );
    wire_type!(
        DelegationPauseResult,
        Object(&[required("paused", &Boolean)], false)
    );
    wire_type!(
        DelegationStatusResult,
        Object(
            &[
                required("active", &List(&Named(&ActiveSubagent::MODEL), usize::MAX)),
                required("paused", &Boolean),
                required("max_spawn_depth", &Integer),
                required("max_concurrent_children", &Integer)
            ],
            false
        )
    );
    wire_type!(
        MessageReactParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                optional("row_id", &Union(&[Integer, Null])),
                optional("newest_role", &Union(&[Text, Null])),
                optional("emoji", &Union(&[Text, Null])),
                optional("author", &Union(&[Named(&ReactionAuthor::MODEL), Null]))
            ],
            false
        )
    );
    wire_type!(
        MessageReactResult,
        Object(
            &[
                required("row_id", &Integer),
                required(
                    "reactions",
                    &List(
                        &Named(&crate::contracts::common::wire::MessageReaction::MODEL),
                        usize::MAX
                    )
                )
            ],
            false
        )
    );
    wire_type!(
        SubagentSteerParams,
        Object(
            &[
                required("session_id", &Text),
                optional("profile", &Union(&[Text, Null])),
                required("subagent_id", &Text),
                required("text", &Text)
            ],
            false
        )
    );
    wire_type!(
        SubagentSteerResult,
        Object(
            &[
                required("status", &Named(&SteerStatus::MODEL)),
                required("subagent_id", &Text),
                required("text", &Text)
            ],
            false
        )
    );
    wire_type!(
        ActiveSubagent,
        Object(
            &[
                required("subagent_id", &Text),
                optional("parent_id", &Union(&[Text, Null])),
                optional("depth", &Union(&[Integer, Null])),
                optional("goal", &Union(&[Text, Null])),
                optional("delegation_id", &Union(&[Text, Null])),
                optional("model", &Union(&[Text, Null])),
                optional("started_at", &Union(&[Number, Null])),
                optional("status", &Union(&[Text, Null])),
                optional("tool_count", &Union(&[Integer, Null])),
                optional("owner_agent_session_id", &Union(&[Text, Null]))
            ],
            true
        )
    );
    wire_type!(ReactionAuthor, Strings(&["user", "agent"]));
    wire_type!(SteerStatus, Strings(&["queued", "rejected"]));
}
