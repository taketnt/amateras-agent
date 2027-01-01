//! Multiplex planning over a caller-supplied local service inventory.
use serde_json::{json, Value};
use std::{collections::BTreeSet, path::PathBuf};

pub const MIGRATE_COMMAND: &str = "amateras gateway migrate --multiplex";

#[derive(Clone, Debug, Default)]
pub struct ProfileGateway {
    pub name: String,
    pub home: PathBuf,
    pub pid: Option<u32>,
    pub services: Vec<(String, bool)>,
    pub run_as_user: Option<String>,
    pub uid: Option<u32>,
    pub runtime_home: Option<PathBuf>,
    pub parked: bool,
}

impl ProfileGateway {
    pub fn has_gateway(&self) -> bool {
        self.pid.is_some() || !self.services.is_empty()
    }

    pub fn has_system_unit(&self) -> bool {
        self.services
            .iter()
            .any(|(kind, system)| kind == "systemd" && *system)
    }

    pub fn to_dict(&self) -> Value {
        let services: Vec<_> = self
            .services
            .iter()
            .map(|(kind, system)| json!({"kind":kind,"system":system}))
            .collect();
        json!({"profile":self.name,"home":self.home,"pid":self.pid,
            "service":services.first(),"services":services,"run_as_user":self.run_as_user,
            "uid":self.uid,"runtime_home":self.runtime_home})
    }
}

#[derive(Debug)]
pub struct MigrationPlan {
    pub primary: ProfileGateway,
    pub secondaries: Vec<ProfileGateway>,
    pub standalone_by_config: Vec<String>,
    pub multiplex_flag_on: bool,
    pub live_served: Option<Vec<String>>,
    pub interrupted: bool,
    pub blockers: Vec<String>,
    pub notices: Vec<String>,
}

impl MigrationPlan {
    pub fn standalone_secondaries(&self) -> impl Iterator<Item = &ProfileGateway> {
        self.secondaries.iter().filter(|p| p.has_gateway())
    }

    pub fn already_multiplexed(&self) -> bool {
        !self.interrupted
            && self.standalone_secondaries().next().is_none()
            && (self.multiplex_flag_on || self.live_served.as_ref().is_some_and(|s| s.len() > 1))
    }

    pub fn expected_served_names(&self) -> BTreeSet<&str> {
        std::iter::once("default")
            .chain(
                self.secondaries
                    .iter()
                    .filter(|p| !p.parked)
                    .map(|p| p.name.as_str()),
            )
            .collect()
    }

    pub fn target_service_kind(&self) -> Option<&(String, bool)> {
        std::iter::once(&self.primary)
            .chain(&self.secondaries)
            .find_map(|p| p.services.first())
    }

    pub fn target_run_as_user(&self) -> Option<&str> {
        std::iter::once(&self.primary)
            .chain(&self.secondaries)
            .find_map(|p| p.run_as_user.as_deref().filter(|s| !s.is_empty()))
    }

    pub fn eligible_for_migration(&self) -> bool {
        self.standalone_secondaries().next().is_some()
            && self.blockers.is_empty()
            && !self.already_multiplexed()
    }

    pub fn to_dict(&self) -> Value {
        let profiles: Vec<_> = std::iter::once(&self.primary)
            .chain(&self.secondaries)
            .map(ProfileGateway::to_dict)
            .collect();
        json!({"default_home":self.primary.home,"profiles":profiles,
            "standalone_by_config":self.standalone_by_config,"multiplex_flag_on":self.multiplex_flag_on,
            "live_served":self.live_served,"already_multiplexed":self.already_multiplexed(),
            "interrupted":self.interrupted,"blockers":self.blockers,"notices":self.notices,
            "eligible":self.eligible_for_migration(),"command":MIGRATE_COMMAND})
    }
}

pub fn build_migration_plan(
    mut profiles: Vec<ProfileGateway>,
    standalone: Vec<String>,
    flag: bool,
    served: Option<Vec<String>>,
    manifest: Option<&Value>,
    blockers: Vec<String>,
) -> Result<MigrationPlan, String> {
    let mut names = BTreeSet::new();
    if profiles
        .iter()
        .any(|p| p.name.is_empty() || !names.insert(p.name.clone()))
    {
        return Err("empty or duplicate profile".into());
    }
    let index = profiles
        .iter()
        .position(|p| p.name == "default")
        .ok_or("missing default")?;
    let primary = profiles.remove(index);
    profiles.retain(|p| !standalone.contains(&p.name));
    let mut interrupted = false;
    if let Some(record) = manifest.filter(|_| flag) {
        let mut required = BTreeSet::from(["default"]);
        if let Some(entries) = record.get("secondaries") {
            for item in entries.as_array().ok_or("invalid migration manifest")? {
                let name = item["profile"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("missing profile")?;
                let home = item["home"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("missing home")?;
                if !profiles
                    .iter()
                    .any(|p| p.parked && p.home == std::path::Path::new(home))
                {
                    required.insert(name);
                }
            }
        }
        interrupted = required.iter().any(|name| {
            !served
                .as_ref()
                .is_some_and(|s| s.iter().any(|v| v == *name))
        });
    }
    let mut plan = MigrationPlan {
        primary,
        secondaries: profiles,
        standalone_by_config: standalone,
        multiplex_flag_on: flag,
        live_served: served,
        interrupted,
        blockers,
        notices: Vec::new(),
    };
    if plan.secondaries.is_empty() {
        plan.notices
            .push("Only one profile exists: nothing to multiplex.".into());
    } else {
        plan.notices = super::gateway_migrate_guards::auto_migration_blockers(&plan);
    }
    Ok(plan)
}

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new("AMATERAS_HOME", InputType::Text, None)]
};

crate::native::inputs::fields! {
    Extra {
        app_id,
        bot_id,
        client_id,
        host,
        port,
    }
}

pub const SERVED_WAIT_SECONDS: f64 = 90.0;
pub const COMPENSATOR_WAIT_SECONDS: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        default_field ["default"],
        flag_was => false,
        secondaries => [],
    }
    Rec {
        pid,
        run_as_user,
        service,
        services,
    }
    Runtime {
        platforms,
    }
}

crate::native::inputs::required! {
    Rec {
        profile,
    }
    Service {
        kind,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Service {
        kind,
        system,
    }
}

crate::native::inputs::edits! {
    UserConfig {
        pop_multiplex_profiles remove ["multiplex_profiles"] => null,
    }
}

crate::native::inputs::assign! {
    Runtime {
        set_platforms ["platforms"],
        set_served_profiles ["served_profiles"] => [],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flag_alone_cannot_confirm_an_interrupted_migration() {
        let profile = |name: &str| ProfileGateway {
            name: name.into(),
            ..Default::default()
        };
        let plan = build_migration_plan(
            vec![profile("default"), profile("a"), profile("b")],
            vec!["b".into()],
            true,
            Some(vec!["default".into()]),
            Some(&json!({"secondaries":[{"profile":"a","home":"/tmp/a"}]})),
            vec![],
        )
        .unwrap();
        assert!(plan.interrupted);
        assert!(!plan.already_multiplexed());
        assert_eq!(
            plan.expected_served_names(),
            BTreeSet::from(["default", "a"])
        );
    }

    #[test]
    fn duplicate_default_is_invalid() {
        let p = ProfileGateway {
            name: "default".into(),
            ..Default::default()
        };
        assert!(
            build_migration_plan(vec![p.clone(), p], vec![], false, None, None, vec![]).is_err()
        );
    }
}
