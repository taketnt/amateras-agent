#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    #[default]
    Active,
    Stale,
    Archived,
}
#[derive(Default, Clone, Debug)]
pub struct Usage {
    pub state: State,
    pub locked: bool,
    pub pinned: bool,
    pub loaded: u64,
    pub last_used: Option<u64>,
}
impl Usage {
    pub fn record_load(&mut self, now: u64) {
        self.loaded = self.loaded.saturating_add(1);
        self.last_used = Some(now.max(self.last_used.unwrap_or(0)));
        if self.state == State::Stale {
            self.state = State::Active
        }
    }
    pub fn mark_stale(&mut self, cutoff: u64) -> bool {
        if self.locked
            || self.pinned
            || self.state != State::Active
            || self.last_used.is_none_or(|n| n >= cutoff)
        {
            return false;
        }
        self.state = State::Stale;
        true
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        installed || {},
    }
    Record {
        agent_created,
        created_by,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Rec {
        created_by,
        last_reused_patch_generation,
        locked,
        patch_generation,
        pinned,
        state,
        use_count,
    }
}

crate::native::inputs::required! {
    Facts {
        changed,
        previous_state,
    }
    Meta {
        name,
    }
    Rec {
        created_by,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cur {
        prune_builtins => false,
    }
    Facts {
        reuse_after_patch,
        reused,
        use_count,
    }
}

crate::native::inputs::assign! {
    Rec {
        set_archived_at ["archived_at"],
        set_created_at ["created_at"],
        set_patch_generation ["patch_generation"],
        set_state ["state"],
    }
}

crate::native::inputs::checks! {
    Rec {
        has_pinned ["pinned"] truthy,
    }
    Record {
        agent_created_is_true ["agent_created"] eq => true,
        created_by_is_agent ["created_by"] eq => "agent",
    }
}
