use std::fs;
use std::time::SystemTime;

use crate::error::Result;
use crate::modes;
use crate::observer::Engine;
use crate::protocol::{LiveState, ObserverInfo, SessionInfo, StateGetReport, Status, WindowInfo};
use crate::state_machine::wall_lock_from_env;

pub fn collect(engine: &Engine, session: SessionInfo) -> Result<Status> {
    let status = engine.status(SystemTime::now())?;
    Ok(Status {
        profile: engine.paths.profile.clone(),
        session,
        live_state: live_state(&status.live),
        mode: Some(status.mode),
        available_modes: modes::available_modes(engine.profile()),
        binds_enabled: status.binds_enabled,
        window: WindowInfo {
            address: status.snapshot.window_address,
            exists: None,
        },
        minecraft_root: status.snapshot.minecraft_root,
        instance_id: status.snapshot.prism_instance_id,
        observer: ObserverInfo {
            observing: status.observing,
            source: status.source_path,
        },
        wall_lock_ms: wall_lock_from_env().as_millis() as u64,
    })
}

pub fn state(engine: &Engine) -> Result<StateGetReport> {
    let status = engine.status(SystemTime::now())?;
    let raw = status
        .source_path
        .as_deref()
        .and_then(|path| fs::read_to_string(path).ok());
    Ok(StateGetReport {
        live_state: live_state(&status.live),
        source: status.source_path,
        raw,
    })
}

fn live_state(live: &crate::observer::LiveStatus) -> LiveState {
    LiveState {
        source: Some(live.source.clone()),
        world: live.world.clone(),
        screen: live.screen.clone(),
        pause: live.pause,
        legacy: live.legacy.clone(),
        wall_lock_active: live.wall_lock_active,
        modified_ms: live
            .modified_ms
            .map(|value| value.min(u64::MAX as u128) as u64),
    }
}
