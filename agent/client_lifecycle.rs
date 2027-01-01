//! Replacing a client retires its cache slot. Active requests keep their handle until completion.
use std::sync::Arc;
pub struct ClientSlot<T> {
    current: Arc<T>,
    generation: u64,
}
impl<T> ClientSlot<T> {
    pub fn new(client: T) -> Self {
        Self {
            current: Arc::new(client),
            generation: 0,
        }
    }
    pub fn acquire(&self) -> (u64, Arc<T>) {
        (self.generation, self.current.clone())
    }
    pub fn replace(&mut self, expected: u64, next: T) -> Result<(), T> {
        if self.generation != expected || self.generation == u64::MAX {
            return Err(next);
        }
        self.current = Arc::new(next);
        self.generation += 1;
        Ok(())
    }
}

crate::native::inputs::fields! {
    RequestKwargs {
        base_url => "",
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    CustomProvider {
        base_url || "",
    }
    Value {
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Cache {
        client,
        in_use,
        key,
        poisoned,
    }
    Process {
        owner_task_id,
        session_id,
        status,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Claims {
        exp,
        sub_field ["sub"],
    }
    Creds {
        base_url,
    }
    Process {
        persist_on_release,
    }
    SingletonNow {
        base_url,
    }
}

crate::native::inputs::assign! {
    Cache {
        set_client ["client"] => null,
        set_in_use ["in_use"],
        set_key ["key"] => null,
        set_poisoned ["poisoned"],
    }
    RequestKwargs {
        set_max_retries ["max_retries"] => 0,
    }
}

crate::native::inputs::checks! {
    Process {
        has_persist_on_release ["persist_on_release"] truthy,
    }
}

crate::native::inputs::normalized! {
    CustomProvider {
        base_url_strip ["base_url"] trim true true => "",
    }
}
