use crate::config::LauncherBackend;
use crate::mcsrlauncher::{self, McsrContext};
use crate::paths::Paths;
use crate::prism::{self, PrismContext};
use crate::protocol::{InstanceEntry, Instances};

pub fn list(paths: &Paths, profile: &crate::config::Profile) -> Instances {
    match profile.minecraft.launcher() {
        LauncherBackend::Mcsr => {
            let ctx = McsrContext::resolve(profile, &paths.env);
            Instances {
                launcher: LauncherBackend::Mcsr.as_str().to_string(),
                base: ctx.base_dir.display().to_string(),
                prefix: String::new(),
                flatpak: false,
                instances: mcsrlauncher::list_instances(&ctx)
                    .into_iter()
                    .map(|instance| InstanceEntry {
                        id: instance.id,
                        name: instance.name,
                        path: instance.path,
                        minecraft_root: instance.minecraft_root,
                        has_hermes: instance.has_hermes,
                        has_instance_cfg: false,
                    })
                    .collect(),
            }
        }
        LauncherBackend::Prism => {
            let ctx = PrismContext::resolve(profile, &paths.env);
            Instances {
                launcher: LauncherBackend::Prism.as_str().to_string(),
                base: ctx.prefix.display().to_string(),
                prefix: ctx.prefix.display().to_string(),
                flatpak: ctx.flatpak,
                instances: prism::list_instances(&ctx)
                    .into_iter()
                    .map(|instance| InstanceEntry {
                        id: instance.id,
                        name: instance.name,
                        path: instance.path,
                        minecraft_root: instance.minecraft_root,
                        has_hermes: instance.has_hermes,
                        has_instance_cfg: instance.has_instance_cfg,
                    })
                    .collect(),
            }
        }
    }
}
