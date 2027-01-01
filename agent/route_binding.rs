use super::{
    backend_identity::BackendIdentity, client_lifecycle::ClientSlot, provider_route_hooks::Probes,
    route_verdicts::Visits,
};
pub struct Binding<T> {
    clients: ClientSlot<T>,
    pub routes: Visits,
    pub probes: Probes,
}
impl<T> Binding<T> {
    pub fn new(route: BackendIdentity, client: T, disable_streaming: bool) -> Self {
        Self {
            clients: ClientSlot::new(client),
            routes: Visits::new(route, disable_streaming),
            probes: Default::default(),
        }
    }
    pub fn acquire(&self) -> (u64, std::sync::Arc<T>) {
        self.clients.acquire()
    }
    /// Validate and create the new client before releasing the existing binding.
    pub fn install(
        &mut self,
        expected: u64,
        route: BackendIdentity,
        fallback: bool,
        create: impl FnOnce(&BackendIdentity) -> Result<T, String>,
    ) -> Result<(), String> {
        if expected != self.clients.acquire().0 {
            return Err("stale route installation".into());
        }
        if route.provider.is_empty() || route.model.is_empty() {
            return Err("incomplete provider route".into());
        }
        let next = create(&route)?;
        self.clients
            .replace(expected, next)
            .map_err(|_| "retired route installation")?;
        self.routes.switch(route, fallback);
        self.probes.clear();
        Ok(())
    }
}

crate::native::records::snapshot! {
    pub struct RouteEntryClient {
        client: serde_json::Value,
        model: String,
        api_mode_explicit: bool,
        api_mode: String,
        pool_choice: serde_json::Value => null,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        base_url || "",
        reasoning_echo => false,
    }
}

crate::native::inputs::required! {
    PreSwap {
        fields,
        snapshot,
    }
    Rt {
        compressor_base_url,
        compressor_context_length,
        compressor_model,
        compressor_provider,
        model,
        provider,
        use_prompt_caching,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Rt {
        compressor_api_mode => "",
        reasoning_config,
    }
}

crate::native::inputs::normalized! {
    Entry {
        base_url_strip ["base_url"] trim false true => "",
    }
}
