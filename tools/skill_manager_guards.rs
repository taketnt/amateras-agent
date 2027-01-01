use super::{
    skill_provenance::Origin,
    skill_usage::{State, Usage},
};
pub fn preflight(
    origin: Origin,
    usage: &Usage,
    read: bool,
    exists: bool,
) -> Result<(), &'static str> {
    super::skill_lock::skill_refusal(usage.locked)?;
    if usage.state == State::Archived {
        return Err("skill archived");
    }
    if origin.automatic() && usage.pinned {
        return Err("skill pinned");
    }
    if exists && origin.is_background_review() && !read {
        return Err("read skill before editing");
    }
    Ok(())
}

crate::native::inputs::required! {
    Existing {
        path,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    UsageRec {
        created_by,
    }
}
