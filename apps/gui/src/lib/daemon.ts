import { invoke } from "@tauri-apps/api/core";

export type Json = any;

export interface ProfileEntry {
  name: string;
  path: string;
  isCurrent: boolean;
  isDefault: boolean;
  valid: boolean;
}

export async function call(
  profile: string | null,
  method: string,
  params: Json = {},
): Promise<Json> {
  try {
    return await invoke<Json>("daemon_call", { profile, method, params });
  } catch (error) {
    if (typeof error === "string") throw new Error(error);
    if (error && typeof error === "object" && "message" in error) {
      throw new Error(String((error as { message: unknown }).message));
    }
    throw new Error(JSON.stringify(error));
  }
}

export const api = {
  status: (profile: string) => call(profile, "status"),
  stateGet: (profile: string) => call(profile, "state.get"),
  profiles: () => call(null, "profiles.list"),
  profileGet: (profile: string) => call(null, "profiles.get", { name: profile }),
  profileCreate: (name: string, base?: string) =>
    call(null, "profiles.create", { name, base: base ?? null }),
  profileDelete: (name: string) => call(null, "profiles.delete", { name }),
  profileDuplicate: (from: string, to: string) =>
    call(null, "profiles.duplicate", { from, to }),
  profileDefault: (name: string) => call(null, "profiles.default", { name }),
  configGet: (profile: string, path?: string) =>
    call(profile, "config.get", path ? { path } : {}),
  configSet: (profile: string, path: string, value: Json) =>
    call(profile, "config.set", { path, value }),
  configReplace: (profile: string, value: Json, name?: string) =>
    call(profile, "config.replace", { value, name: name ?? null }),
  configValidate: (profile?: string) =>
    call(profile ?? null, "config.validate", profile ? { name: profile } : {}),
  configValidateValue: (profile: string, value: Json) =>
    call(profile, "config.validateValue", { value }),
  instances: (profile: string) => call(profile, "instances.list"),
  deps: (profile: string) => call(profile, "deps.check"),
  monitorsGet: (profile: string) => call(profile, "monitors.get"),
  monitorsSet: (profile: string, config: Json) =>
    call(profile, "monitors.set", { config }),
  monitorsApply: (profile: string) => call(profile, "monitors.apply"),
  monitorsRestore: (profile: string) => call(profile, "monitors.restore"),
  programsPreview: (
    profile: string,
    name: string,
    command: string,
    rememberPid: boolean,
  ) =>
    call(profile, "programs.preview", {
      name: name || null,
      command,
      rememberPid,
    }),
  sessionStart: (profile: string, startTools = true, closePrism = false) =>
    call(profile, "session.start", { startTools, closePrism }),
  sessionStop: (profile: string) => call(profile, "session.stop"),
  binds: (profile: string) => call(profile, "binds.list"),
  bindsSet: (profile: string, kind: string, key: string, value?: Json) =>
    call(profile, "binds.set", { kind, key, value: value ?? null }),
  bindsRemove: (profile: string, kind: string, key?: string) =>
    call(profile, "binds.remove", { kind, key: key ?? null }),
  audioStatus: (profile: string) => call(profile, "audio.status"),
  audioEnable: (profile: string, target?: string) =>
    call(profile, "audio.enable", { target: target ?? null }),
  audioDisable: (profile: string) => call(profile, "audio.disable"),
  worldsDelete: (profile: string, regex: string, keep: number) =>
    call(profile, "worlds.delete", { regex, keep }),
  logTail: (profile: string, file: string, lines = 100) =>
    call(profile, "log.tail", { file, lines }),
  jarsList: (profile: string) => call(profile, "jars.list"),
  repositoriesAdd: (profile: string, name: string, repository: string) =>
    call(profile, "repositories.add", { name, repository }),
  repositoriesUpdate: (
    profile: string,
    name: string,
    newName: string,
    repository: string,
  ) =>
    call(profile, "repositories.update", { name, newName, repository }),
  repositoriesRemove: (profile: string, name: string) =>
    call(profile, "repositories.remove", { name }),
  openUrl: async (url: string) => {
    try {
      await invoke("open_url", { url });
    } catch (error) {
      throw new Error(typeof error === "string" ? error : String(error));
    }
  },
  version: () => call(null, "version"),
};
