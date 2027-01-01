use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/webapp-access/status", "webapp_access_status")
        .router("webapp_access")
        .surface("web_access")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/webapp-access/start", "start_webapp_access")
        .router("webapp_access")
        .surface("web_access")
        .body("StartBody", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("POST", "/api/webapp-access/stop", "stop_webapp_access")
        .router("webapp_access")
        .surface("web_access")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new(
        "POST",
        "/api/webapp-access/restart",
        "restart_webapp_access",
    )
    .router("webapp_access")
    .surface("web_access")
    .params(&[Param::new("profile", Kind::Str, false)]),
];

pub const CHANGE_POLL_SECONDS: f64 = 0.05;
pub const RESTART_FOLLOW_SECONDS: f64 = 90.0;

crate::native::inputs::required! {
    Record {
        replaces,
        restart_pid,
        started_at,
        step,
    }
    Result {
        restart_pid,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Record {
        restart_pid ["restart_pid"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Failure {
        pid,
    }
    Result {
        restart_pid,
        restart_started,
    }
    Status {
        restart_failure || {},
    }
}

crate::native::inputs::assign! {
    Record {
        set_step ["step"],
    }
}

crate::native::inputs::checks! {
    Result {
        has_restart_started ["restart_started"] truthy,
        restart_pid_is_not_null ["restart_pid"] ne => null,
    }
}
