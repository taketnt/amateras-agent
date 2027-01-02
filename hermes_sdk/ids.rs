//! SDK identities are distinct even where the same string appears on the wire.
macro_rules! identifier {
    ($($name:ident),*) => {$(
        #[derive(Clone,Debug,Eq,PartialEq,Hash,PartialOrd,Ord)]
        pub struct $name(pub String);
        impl From<String> for $name{fn from(s:String)->Self{Self(s)}}
        impl From<&str> for $name{fn from(s:&str)->Self{Self(s.into())}}
        impl AsRef<str> for $name{fn as_ref(&self)->&str{&self.0}}
        impl std::fmt::Display for $name{
            fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str(&self.0)}
        }
    )*};
}
identifier!(
    ApiRequestId,
    ConversationId,
    MemberId,
    PluginId,
    RequestId,
    RoomId,
    SenderId,
    SessionId,
    SessionKey,
    SubagentId,
    TaskId,
    ThreadId,
    ToolCallId,
    TurnId
);
impl From<crate::persistence::core::identity::SessionId> for SessionId {
    fn from(s: crate::persistence::core::identity::SessionId) -> Self {
        Self(s.0)
    }
}
impl From<SessionId> for crate::persistence::core::identity::SessionId {
    fn from(s: SessionId) -> Self {
        Self(s.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_wrap_the_wire_string() {
        let id = TurnId::from("t-1");
        assert_eq!(id.to_string(), "t-1");
        assert_eq!(id.as_ref(), "t-1");
        assert_eq!(
            SessionKey::from(String::from("agent:main:x")).0,
            "agent:main:x"
        );
        let stored = crate::persistence::core::identity::SessionId("s".into());
        assert_eq!(SessionId::from(stored).0, "s");
    }
}
