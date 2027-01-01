pub fn mutation_refusal_status(reason: &str) -> u16 {
    match reason {
        "permission_denied" | "profile_mismatch" => 403,
        "not_found" => 404,
        "invalid_params" => 400,
        "invalid_project" => 422,
        "runtime_draining" | "storage_unavailable" => 503,
        _ => 409,
    }
}

crate::hermes_cli::config::readers! {
    Cfg {
        auto_archive => false,
        auto_archive_days => 3,
        min_interval_hours => 24,
    }
}

crate::native::inputs::fields! {
    Params {
        expected_generation,
    }
}

pub const AUTO_ARCHIVE_CHECK_INTERVAL_S: f64 = 300.0;

crate::native::inputs::required! {
    Item {
        session,
    }
    Native {
        profile_id,
        subject,
    }
    Params {
        expected_generation,
        expected_revision,
        operation,
        payload,
        request_id,
        session_id,
    }
    Payload {
        sessions,
    }
    Row {
        is_active,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cfg {
        auto_archive => false,
        auto_archive_days => 3,
        min_interval_hours => 24,
    }
    Row {
        turn_started_at,
    }
    Session {
        last_active,
        profile_home,
        running,
    }
}

crate::native::inputs::assign! {
    Call {
        set_expected_generation ["expected_generation"],
    }
    Params {
        set_expected_generation ["expected_generation"],
    }
    Row {
        set_turn_started_at ["turn_started_at"] => null,
    }
}

crate::native::inputs::checks! {
    Params {
        expected_generation_is_not_null ["expected_generation"] ne => null,
    }
    Row {
        turn_started_at_is_not_null ["turn_started_at"] ne => null,
    }
}
