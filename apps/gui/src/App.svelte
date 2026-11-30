<script lang="ts">
  import { onMount } from "svelte";
  import Switch from "./lib/Switch.svelte";
  import { api, type ProfileEntry } from "./lib/daemon";

  type Tab =
    | "dashboard"
    | "profile"
    | "modes"
    | "programs"
    | "monitors"
    | "tools"
    | "settings";

  const tabs: { id: Tab; label: string }[] = [
    { id: "dashboard", label: "Dashboard" },
    { id: "profile", label: "Profile" },
    { id: "modes", label: "Modes" },
    { id: "programs", label: "Programs" },
    { id: "monitors", label: "Monitors" },
    { id: "tools", label: "Tools & Repos" },
    { id: "settings", label: "Settings" },
  ];

  let tab: Tab = "dashboard";
  let profile = localStorage.getItem("hyprmcsr.profile") ?? "default";
  let profiles: ProfileEntry[] = [];
  let advanced = localStorage.getItem("hyprmcsr.advanced") === "1";
  let mounted = false;
  let loading = true;
  let busy = false;
  let error = "";
  let notice = "";

  let status: any = null;
  let state: any = null;
  let repos: Record<string, string> = {};

  let profileConfig: any = null;
  let profileWarnings: string[] = [];
  let instances: any[] = [];
  let instancesPrefix = "";
  let advJson = "";
  let advMessage = "";
  let modeSwitchJson = "";
  let onStartJson = "";
  let onDestroyJson = "";
  let onToggleBindsJson = "";
  let rawMessage = "";

  let programName = "";
  let programCommand = "";
  let programRememberPid = true;

  let showWizard = false;
  let wizardBusy = false;
  let wizardError = "";
  let wizardName = "default";
  let wizardInstance = "";
  let wizardFlatpak = false;
  let wizardObserve = true;
  let wizardAutoLaunch = true;
  let wizardWrapper = true;
  let wizardInstances: any[] = [];
  let wizardPrefix = "";
  let wizardDeps: any = null;

  async function guard<T>(fn: () => Promise<T>): Promise<T | undefined> {
    busy = true;
    error = "";
    try {
      return await fn();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
    return undefined;
  }

  function setAdvanced(value: boolean) {
    advanced = value;
    localStorage.setItem("hyprmcsr.advanced", value ? "1" : "0");
    if (value && !profileConfig) loadProfileEditor();
  }

  async function refreshProfiles() {
    const result = await api.profiles();
    profiles = result.profiles ?? [];
    if (!profiles.some((entry) => entry.name === profile)) {
      profile =
        profiles.find((entry) => entry.isDefault)?.name ??
        profiles.find((entry) => entry.isCurrent)?.name ??
        profiles[0]?.name ??
        "default";
      localStorage.setItem("hyprmcsr.profile", profile);
    }
  }

  async function refreshStatus() {
    if (!profile) return;
    status = await api.status(profile);
  }

  async function refreshState() {
    if (!profile) return;
    try {
      state = await api.stateGet(profile);
    } catch {
      state = null;
    }
  }

  async function refreshAll() {
    await guard(async () => {
      await refreshProfiles();
      await refreshStatus();
      await refreshState();
      loading = false;
      if (!profiles.length) openWizard();
    });
  }

  async function chooseProfile(name: string) {
    profile = name;
    localStorage.setItem("hyprmcsr.profile", profile);
    profileConfig = null;
    monitorData = null;
    monitorJson = "";
    resetModeForm();
    await refreshAll();
    if (tab === "profile" || tab === "programs" || tab === "modes") {
      await loadProfileEditor();
    }
    if (tab === "modes") await loadBinds();
    if (tab === "monitors") await loadMonitors();
    if (tab === "programs" || tab === "tools") await loadTools();
    if (tab === "settings") {
      await loadProfileEditor();
      await loadSettings();
    }
  }

  function selectProfile(event: Event) {
    const next = (event.target as HTMLSelectElement).value;
    chooseProfile(next);
  }

  function setTab(next: Tab) {
    tab = next;
    error = "";
    notice = "";
    if (next === "profile" || next === "programs") loadProfileEditor();
    if (next === "programs") loadTools();
    if (next === "modes") {
      loadBinds();
      if (!profileConfig) loadProfileEditor();
    }
    if (next === "tools") loadTools();
    if (next === "settings") {
      if (!profileConfig) loadProfileEditor();
      loadSettings();
    }
    if (next === "monitors") loadMonitors();
  }

  onMount(() => {
    mounted = true;
    refreshAll();
    window.addEventListener("keydown", handleCapture);
    const timer = setInterval(() => {
      if (tab === "dashboard" && !busy) {
        refreshStatus().catch(() => {});
        refreshState().catch(() => {});
      }
    }, 2000);
    return () => {
      clearInterval(timer);
      window.removeEventListener("keydown", handleCapture);
    };
  });

  // Dashboard -------------------------------------------------------------
  $: sessionStatus = status?.session?.status ?? "stopped";
  $: observerRunning = Boolean(status?.observer?.observing);
  $: liveSource = status?.liveState?.source ?? "none";
  $: sessionRunning = sessionStatus === "running";

  function sessionLabel(value: string): string {
    return (
      {
        stopped: "Stopped",
        starting: "Starting",
        running: "Running",
        stopping: "Stopping",
      }[value] ?? value
    );
  }

  function stateLabel(value: string): string {
    return (
      {
        none: "Unknown",
        wall: "Wall",
        "in-world": "In world",
        inworld: "In world",
        loading: "Loading",
        menu: "Menu",
      }[value] ?? value
    );
  }

  async function startSession() {
    await guard(async () => {
      const result = await api.sessionStart(profile);
      notice = `Session started · ${result.bindsApplied ?? 0} binds · ${
        result.monitorsApplied ?? 0
      } monitors`;
      await refreshStatus();
    });
  }

  async function stopSession() {
    await guard(async () => {
      const result = await api.sessionStop(profile);
      notice = `Session stopped · ${result.bindsRemoved ?? 0} binds removed · ${
        result.monitorsRestored ?? 0
      } monitors restored`;
      await refreshStatus();
    });
  }

  // Profile ---------------------------------------------------------------
  function ensureProfileShape(config: any) {
    config.minecraft = config.minecraft ?? {};
    config.minecraft.prismLauncher = config.minecraft.prismLauncher ?? {};
    config.minecraft.observeState = config.minecraft.observeState ?? {};
    config.minecraft.prismLauncher.autoReplaceWrapperCommand =
      config.minecraft.prismLauncher.autoReplaceWrapperCommand ?? {};
  }

  function cloneConfig(): any {
    return JSON.parse(JSON.stringify(profileConfig ?? {}));
  }

  function updateConfig(mutator: (config: any) => void) {
    if (!profileConfig) return;
    const next = cloneConfig();
    ensureProfileShape(next);
    mutator(next);
    profileConfig = next;
    syncAdvancedText();
  }

  function pathValue(root: any, path: string): any {
    return path.split(".").reduce((value: any, part) => value?.[part], root);
  }

  function configString(path: string, value: string) {
    updateConfig((config) => {
      const parts = path.split(".");
      let target = config;
      for (const part of parts.slice(0, -1)) {
        if (typeof target[part] !== "object" || target[part] === null) {
          target[part] = {};
        }
        target = target[part];
      }
      const last = parts[parts.length - 1];
      const trimmed = value.trim();
      if (trimmed === "") delete target[last];
      else target[last] = trimmed;
    });
  }

  function configBool(path: string, value: boolean) {
    updateConfig((config) => {
      const parts = path.split(".");
      let target = config;
      for (const part of parts.slice(0, -1)) {
        if (typeof target[part] !== "object" || target[part] === null) {
          target[part] = {};
        }
        target = target[part];
      }
      target[parts[parts.length - 1]] = value;
    });
  }

  function syncAdvancedText() {
    if (!profileConfig) return;
    advJson = JSON.stringify(profileConfig, null, 2);
    modeSwitchJson = JSON.stringify(profileConfig.modeSwitch ?? {}, null, 2);
    onStartJson = JSON.stringify(profileConfig.onStart ?? [], null, 2);
    onDestroyJson = JSON.stringify(profileConfig.onDestroy ?? [], null, 2);
    onToggleBindsJson = JSON.stringify(profileConfig.onToggleBinds ?? [], null, 2);
  }

  async function loadProfileEditor() {
    if (!profiles.some((entry) => entry.name === profile)) {
      profileConfig = null;
      return;
    }
    await guard(async () => {
      const selected = profile;
      const result = await api.profileGet(selected);
      if (selected !== profile) return;
      profileConfig = result.config ?? {};
      ensureProfileShape(profileConfig);
      profileWarnings = result.warnings ?? [];
      advMessage = "";
      rawMessage = "";
      syncAdvancedText();
      const inst = await api.instances(selected);
      if (selected !== profile) return;
      instances = inst.instances ?? [];
      instancesPrefix = inst.prefix ?? "";
    });
  }

  async function persistProfile() {
    if (!profileConfig) return;
    const launcher = profileConfig.minecraft?.prismLauncher;
    if (
      launcher &&
      typeof launcher.instanceId === "string" &&
      !launcher.instanceId.trim()
    ) {
      delete launcher.instanceId;
    }
    await api.configReplace(profile, profileConfig);
    syncAdvancedText();
    await refreshProfiles();
    await refreshStatus();
  }

  async function saveProfile() {
    await guard(async () => {
      await persistProfile();
      notice = "Profile saved.";
    });
  }

  function applyAdvJson() {
    try {
      const value = JSON.parse(advJson);
      ensureProfileShape(value);
      profileConfig = value;
      syncAdvancedText();
      advJson = JSON.stringify(profileConfig, null, 2);
      advMessage = "JSON applied. Use “Save JSON” to write it.";
    } catch (e) {
      advMessage = `Invalid JSON: ${e instanceof Error ? e.message : String(e)}`;
    }
  }

  async function validateEditorJson() {
    try {
      const value = JSON.parse(advJson);
      const result = await api.configValidateValue(profile, value);
      advMessage = result.valid
        ? `Valid${result.warnings?.length ? ` · ${result.warnings.join(" · ")}` : ""}`
        : `Invalid: ${(result.errors ?? []).join(" · ")}`;
    } catch (e) {
      advMessage = `Invalid JSON: ${e instanceof Error ? e.message : String(e)}`;
    }
  }

  async function saveAdv() {
    await guard(async () => {
      const value = JSON.parse(advJson);
      ensureProfileShape(value);
      await api.configReplace(profile, value);
      profileConfig = value;
      syncAdvancedText();
      notice = "Profile saved.";
      await refreshProfiles();
      await refreshStatus();
    });
  }

  function applyModeSwitch() {
    try {
      const parsed = JSON.parse(modeSwitchJson);
      updateConfig((config) => {
        config.modeSwitch = parsed;
      });
      rawMessage = "Mode configuration applied.";
    } catch (e) {
      rawMessage = `Invalid mode JSON: ${e instanceof Error ? e.message : String(e)}`;
    }
  }

  function applyRawArray(field: "onStart" | "onDestroy" | "onToggleBinds", text: string) {
    try {
      const parsed = JSON.parse(text);
      if (!Array.isArray(parsed)) throw new Error("expected a JSON array");
      updateConfig((config) => {
        config[field] = parsed;
      });
      rawMessage = `${field} applied.`;
    } catch (e) {
      rawMessage = `${field}: ${e instanceof Error ? e.message : String(e)}`;
    }
  }

  $: deprecatedNotes = profileConfig
    ? [
        profileConfig.minecraft?.observeLog
          ? "minecraft.observeLog is deprecated. Use minecraft.observeState."
          : null,
        profileConfig.minecraft?.prismPrefix
          ? "minecraft.prismPrefix is deprecated. Use minecraft.prismLauncher.prismPrefix."
          : null,
        profileConfig.minecraft?.prismWrapperCommand
          ? "minecraft.prismWrapperCommand is deprecated. Use minecraft.prismLauncher."
          : null,
      ].filter(Boolean)
    : [];

  // Profile management ----------------------------------------------------
  async function openWizard() {
    showWizard = true;
    wizardError = "";
    wizardBusy = true;
    wizardName = profiles.some((entry) => entry.name === "default") ? "" : "default";
    wizardInstance = "";
    wizardFlatpak = false;
    wizardObserve = true;
    wizardAutoLaunch = true;
    wizardWrapper = true;
    error = "";
    try {
      const result = await api.instances(profile);
      wizardInstances = result.instances ?? [];
      wizardPrefix = result.prefix ?? "";
      wizardFlatpak = result.flatpak ?? false;
      wizardInstance = wizardInstances[0]?.id ?? "";
      wizardDeps = await api.deps(profile);
    } catch (e) {
      wizardError = e instanceof Error ? e.message : String(e);
    } finally {
      wizardBusy = false;
    }
  }

  function closeWizard() {
    if (wizardBusy) return;
    showWizard = false;
  }

  async function createWizard() {
    const name = wizardName.trim();
    if (!name) {
      wizardError = "Please enter a profile name.";
      return;
    }
    if (name === "." || name === ".." || !/^[A-Za-z0-9._-]+$/.test(name)) {
      wizardError =
        "Invalid name. Use letters, numbers, dots, underscores and hyphens.";
      return;
    }
    if (profiles.some((entry) => entry.name === name)) {
      wizardError = `Profile “${name}” already exists.`;
      return;
    }
    wizardBusy = true;
    wizardError = "";
    try {
      await api.profileCreate(name);
      const created = await api.profileGet(name);
      const config = created.config ?? {};
      ensureProfileShape(config);
      config.minecraft.observeState = {
        ...(config.minecraft.observeState ?? {}),
        enabled: wizardObserve,
      };
      config.minecraft.prismLauncher.flatpak = wizardFlatpak;
      if (wizardInstance.trim()) {
        config.minecraft.prismLauncher.instanceId = wizardInstance.trim();
      } else {
        delete config.minecraft.prismLauncher.instanceId;
      }
      config.minecraft.prismLauncher.autoLaunch = wizardAutoLaunch;
      config.minecraft.prismLauncher.autoReplaceWrapperCommand = {
        ...(config.minecraft.prismLauncher.autoReplaceWrapperCommand ?? {}),
        enabled: wizardWrapper,
      };
      await api.configReplace(profile, config, name);
      profile = name;
      localStorage.setItem("hyprmcsr.profile", profile);
      showWizard = false;
      await refreshProfiles();
      await refreshStatus();
      await refreshState();
      await loadProfileEditor();
      notice = `Profile “${name}” created and selected.`;
      tab = "dashboard";
    } catch (e) {
      wizardError = e instanceof Error ? e.message : String(e);
    } finally {
      wizardBusy = false;
    }
  }

  async function duplicateProfile() {
    const target = prompt(`Duplicate profile “${profile}” as:`, `${profile}-copy`);
    if (!target) return;
    await guard(async () => {
      await api.profileDuplicate(profile, target.trim());
      await refreshProfiles();
      notice = `Profile copied to “${target.trim()}”.`;
    });
  }

  async function setDefaultProfile() {
    await guard(async () => {
      await api.profileDefault(profile);
      await refreshProfiles();
      notice = `“${profile}” is now the default profile.`;
    });
  }

  async function deleteProfile() {
    if (!confirm(`Delete profile “${profile}”? This cannot be undone.`)) {
      return;
    }
    await guard(async () => {
      await api.profileDelete(profile);
      await refreshProfiles();
      notice = "Profile deleted.";
    });
  }

  // Programs --------------------------------------------------------------
  interface ProgramRow {
    index: number;
    command: string;
    pid: string | null;
  }

  function commandText(command: any): string {
    if (typeof command === "string") return command;
    if (command && typeof command === "object" && typeof command.exec === "string") {
      return command.exec;
    }
    return JSON.stringify(command);
  }

  function pidFromCommand(command: string): string | null {
    const match = command.match(/\$STATE_DIR\/([A-Za-z0-9._-]+)\.pid/);
    return match ? match[1] : null;
  }

  $: programRows = (profileConfig?.onStart ?? [])
    .map((entry: any, index: number) =>
      typeof entry === "string"
        ? { index, command: entry, pid: pidFromCommand(entry) }
        : null,
    )
    .filter(Boolean) as ProgramRow[];
  $: hiddenCommandCount = (profileConfig?.onStart ?? []).filter(
    (entry: any) => typeof entry !== "string",
  ).length;

  interface RunJarProgram {
    name: string;
    repository: string | null;
    enabled: boolean;
    command: string | null;
  }

  function runJarNameFromCommand(command: string): string | null {
    if (!/\brun-jar\b/i.test(command)) return null;
    if (!/(?:\$HYPRMCSR|hyprmcsr)/i.test(command)) return null;
    const match = command.match(/\brun-jar\s+["']?([^\s"';&|]+)/i);
    return match ? match[1] : null;
  }

  $: configuredRunJars = (() => {
    const map = new Map<string, { name: string; command: string }>();
    for (const entry of profileConfig?.onStart ?? []) {
      if (typeof entry !== "string") continue;
      const name = runJarNameFromCommand(entry);
      if (name) map.set(name.toLowerCase(), { name, command: entry });
    }
    return map;
  })();

  $: runJarPrograms = (() => {
    const byName = new Map<string, RunJarProgram>();
    for (const [name, repository] of Object.entries(repos ?? {})) {
      byName.set(name.toLowerCase(), {
        name,
        repository,
        enabled: false,
        command: null,
      });
    }
    for (const [key, entry] of configuredRunJars) {
      const existing = byName.get(key);
      if (existing) {
        existing.enabled = true;
        existing.command = entry.command;
      } else {
        byName.set(key, {
          name: entry.name,
          repository: null,
          enabled: true,
          command: entry.command,
        });
      }
    }
    return Array.from(byName.values()).sort((a, b) =>
      a.name.localeCompare(b.name, undefined, { sensitivity: "base" }),
    );
  })();

  async function toggleRunJar(program: RunJarProgram) {
    const enable = !program.enabled;
    await guard(async () => {
      updateConfig((config) => {
        config.onStart = config.onStart ?? [];
        const key = program.name.toLowerCase();
        config.onStart = config.onStart.filter((entry: any) => {
          if (typeof entry !== "string") return true;
          const name = runJarNameFromCommand(entry);
          return !name || name.toLowerCase() !== key;
        });
        if (enable) {
          config.onStart.push(`$HYPRMCSR run-jar ${program.name}`);
        }
      });
      await persistProfile();
      notice = enable
        ? `run-jar ${program.name} enabled.`
        : `run-jar ${program.name} disabled.`;
    });
  }

  function slugify(value: string): string {
    return (
      value
        .trim()
        .replace(/[^A-Za-z0-9._-]/g, "-")
        .replace(/^-+|-+$/g, "") || "program"
    );
  }

  $: previewSlug = slugify(
    programName.trim() || programCommand.trim().split(/\s+/)[0] || "program",
  );
  $: previewStart = programCommand.trim()
    ? programRememberPid
      ? `${programCommand.trim()} & echo $! > "$STATE_DIR/${previewSlug}.pid"`
      : programCommand.trim()
    : "";
  $: previewDestroy =
    programCommand.trim() && programRememberPid
      ? `kill "$(cat "$STATE_DIR/${previewSlug}.pid")" >/dev/null 2>&1 || true`
      : "";

  async function addProgram() {
    const command = programCommand.trim();
    if (!command) {
      error = "Please enter a command.";
      return;
    }
    await guard(async () => {
      if (!profileConfig) await loadProfileEditor();
      if (!profileConfig) return;
      const plan = await api.programsPreview(
        profile,
        programName,
        command,
        programRememberPid,
      );
      updateConfig((config) => {
        config.onStart = config.onStart ?? [];
        config.onDestroy = config.onDestroy ?? [];
        config.onStart.push(plan.onStart);
        if (plan.onDestroy) config.onDestroy.push(plan.onDestroy);
      });
      await persistProfile();
      programName = "";
      programCommand = "";
      notice = programRememberPid
        ? `Program “${plan.name}” added (PID will be killed on exit).`
        : `Program “${plan.name}” added.`;
    });
  }

  async function removeProgram(row: ProgramRow) {
    await guard(async () => {
      updateConfig((config) => {
        config.onStart = (config.onStart ?? []).filter(
          (_: any, index: number) => index !== row.index,
        );
        if (row.pid) {
          config.onDestroy = (config.onDestroy ?? []).filter(
            (entry: any) => !commandText(entry).includes(`$STATE_DIR/${row.pid}.pid`),
          );
        }
      });
      await persistProfile();
      notice = "Program removed.";
    });
  }

  // Modes -----------------------------------------------------------------
  let binds: any = { toggleBinds: "", modeSwitch: {}, custom: {} };
  let toggleKey = "";
  let modeFormName = "";
  let modeFormSize = "";
  let modeFormSensitivity = "";
  let modeFormKey = "";
  let modeEditOriginal: string | null = null;
  let customKey = "";
  let customValue = "";
  let captureTarget: "toggle" | "mode" | "custom" | null = null;
  let captureMessage = "";

  function normalizedBind(key: string): string {
    return key.replace(/\s+/g, " ").trim().toUpperCase();
  }

  function bindEntries(): [string, string][] {
    const entries: [string, string][] = [];
    if (binds.toggleBinds) entries.push(["toggle", binds.toggleBinds]);
    for (const [mode, bind] of Object.entries(binds.modeSwitch ?? {})) {
      entries.push([`mode:${mode}`, String(bind)]);
    }
    for (const key of Object.keys(binds.custom ?? {})) {
      entries.push([`custom:${key}`, key]);
    }
    return entries;
  }

  function conflictFor(key: string, exclude: string): string | null {
    if (!key.trim()) return null;
    const needle = normalizedBind(key);
    const hit = bindEntries().find(
      ([label, bind]) => label !== exclude && normalizedBind(bind) === needle,
    );
    return hit ? hit[0].replace("mode:", "Mode ").replace("custom:", "Custom ") : null;
  }

  $: toggleConflict = conflictFor(toggleKey, "toggle");
  $: modeConflict = conflictFor(
    modeFormKey,
    modeEditOriginal ? `mode:${modeEditOriginal}` : `mode:${modeFormName.trim()}`,
  );
  $: customConflict = conflictFor(customKey, `custom:${customKey}`);
  $: modeRows = Object.entries(profileConfig?.modeSwitch?.modes ?? {})
    .map(([name, config]: [string, any]) => ({
      name,
      size: config?.size ?? "",
      sensitivity: config?.sensitivity != null ? String(config.sensitivity) : "",
      key: binds.modeSwitch?.[name] ?? "",
    }))
    .sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));

  function hyprKeyFromEvent(event: KeyboardEvent): string | null {
    if (["Control", "Shift", "Alt", "Meta"].includes(event.key)) return null;
    const special: Record<string, string> = {
      " ": "SPACE",
      Escape: "ESCAPE",
      Enter: "RETURN",
      Tab: "TAB",
      Backspace: "BACKSPACE",
      Delete: "DELETE",
      Insert: "INSERT",
      Home: "HOME",
      End: "END",
      PageUp: "PRIOR",
      PageDown: "NEXT",
      ArrowUp: "UP",
      ArrowDown: "DOWN",
      ArrowLeft: "LEFT",
      ArrowRight: "RIGHT",
      ";": "SEMICOLON",
      "=": "EQUAL",
      ",": "COMMA",
      ".": "PERIOD",
      "/": "SLASH",
      "-": "MINUS",
      "[": "BRACKETLEFT",
      "]": "BRACKETRIGHT",
      "\\": "BACKSLASH",
      "'": "APOSTROPHE",
      "`": "GRAVE",
    };
    let key = special[event.key] ?? event.key;
    if (/^F\d{1,2}$/.test(key)) key = key.toUpperCase();
    else if (key.length === 1) key = key.toUpperCase();
    else if (key.startsWith("Key")) key = key.slice(3).toUpperCase();
    else if (key.length > 1) key = key.toUpperCase();
    const mods: string[] = [];
    if (event.ctrlKey) mods.push("CTRL");
    if (event.altKey) mods.push("ALT");
    if (event.shiftKey) mods.push("SHIFT");
    if (event.metaKey) mods.push("SUPER");
    return mods.length ? `${mods.join(" ")}, ${key}` : `,${key}`;
  }

  function startCapture(target: "toggle" | "mode" | "custom") {
    captureTarget = target;
    captureMessage = "Press a key combination · Escape cancels.";
  }

  function handleCapture(event: KeyboardEvent) {
    if (!captureTarget) return;
    if (
      event.key === "Escape" &&
      !event.ctrlKey &&
      !event.altKey &&
      !event.shiftKey &&
      !event.metaKey
    ) {
      captureTarget = null;
      captureMessage = "";
      return;
    }
    const spec = hyprKeyFromEvent(event);
    if (!spec) return;
    event.preventDefault();
    if (captureTarget === "toggle") toggleKey = spec;
    else if (captureTarget === "mode") modeFormKey = spec;
    else customKey = spec;
    captureMessage = `Captured: ${spec}`;
    captureTarget = null;
  }

  async function loadBinds() {
    await guard(async () => {
      binds = await api.binds(profile);
      toggleKey = binds.toggleBinds ?? "";
    });
  }

  async function setToggle() {
    if (!toggleKey.trim()) return;
    await guard(async () => {
      binds = await api.bindsSet(profile, "toggle", toggleKey.trim());
      notice = "Toggle bind saved.";
    });
  }

  async function removeToggle() {
    await guard(async () => {
      binds = await api.bindsRemove(profile, "toggle");
      toggleKey = "";
      notice = "Toggle bind removed.";
    });
  }

  function resetModeForm() {
    modeEditOriginal = null;
    modeFormName = "";
    modeFormSize = "";
    modeFormSensitivity = "";
    modeFormKey = "";
    captureTarget = null;
  }

  function editMode(name: string) {
    const config = profileConfig?.modeSwitch?.modes?.[name] ?? {};
    modeEditOriginal = name;
    modeFormName = name;
    modeFormSize = config.size ?? "";
    modeFormSensitivity =
      config.sensitivity != null ? String(config.sensitivity) : "";
    modeFormKey = binds.modeSwitch?.[name] ?? "";
    captureTarget = null;
  }

  function sensitivityValue(text: string, original: any): string | number | undefined {
    const trimmed = text.trim();
    if (!trimmed) return undefined;
    const numeric = Number(trimmed);
    const isNumber = Number.isFinite(numeric);
    if (typeof original === "string") return trimmed;
    if (typeof original === "number") return isNumber ? numeric : trimmed;
    return isNumber ? numeric : trimmed;
  }

  async function saveMode() {
    const name = modeFormName.trim();
    if (!name) {
      error = "Please enter a mode name.";
      return;
    }
    if (!/^[A-Za-z0-9._-]+$/.test(name)) {
      error =
        "Invalid mode name. Use letters, numbers, dots, underscores and hyphens.";
      return;
    }
    const size = modeFormSize.trim();
    if (size && size !== "fullscreen" && !/^[1-9]\d*x[1-9]\d*$/.test(size)) {
      error = "Invalid size. Use WxH (e.g. 350x750) or fullscreen.";
      return;
    }
    const key = modeFormKey.trim();
    const exclude = modeEditOriginal ? `mode:${modeEditOriginal}` : `mode:${name}`;
    const conflict = conflictFor(key, exclude);
    if (conflict) {
      error = `Hotkey already used by ${conflict}.`;
      return;
    }
    const modes = profileConfig?.modeSwitch?.modes ?? {};
    if ((!modeEditOriginal || modeEditOriginal !== name) && modes[name]) {
      error = `Mode “${name}” already exists.`;
      return;
    }
    const originalName = modeEditOriginal;
    await guard(async () => {
      updateConfig((config) => {
        config.modeSwitch = config.modeSwitch ?? { default: {}, modes: {} };
        config.modeSwitch.modes = config.modeSwitch.modes ?? {};
        config.binds = config.binds ?? {};
        config.binds.modeSwitch = config.binds.modeSwitch ?? {};
        const modeMap = config.modeSwitch.modes;
        const bindMap = config.binds.modeSwitch;
        const existing = originalName ? modeMap[originalName] : undefined;
        if (originalName && originalName !== name) {
          delete modeMap[originalName];
          delete bindMap[originalName];
        }
        const nextMode = { ...(existing ?? modeMap[name] ?? {}) };
        if (size) nextMode.size = size;
        else delete nextMode.size;
        const sensitivity = sensitivityValue(modeFormSensitivity, nextMode.sensitivity);
        if (sensitivity === undefined) delete nextMode.sensitivity;
        else nextMode.sensitivity = sensitivity;
        modeMap[name] = nextMode;
        if (key) bindMap[name] = key;
        else delete bindMap[name];
      });
      await persistProfile();
      binds = await api.binds(profile);
      toggleKey = binds.toggleBinds ?? "";
      resetModeForm();
      notice = originalName
        ? `Mode “${name}” saved.`
        : `Mode “${name}” added.`;
    });
  }

  async function deleteMode(name: string) {
    if (!confirm(`Delete mode “${name}” and its hotkey?`)) return;
    await guard(async () => {
      updateConfig((config) => {
        if (config.modeSwitch?.modes) delete config.modeSwitch.modes[name];
        if (config.binds?.modeSwitch) delete config.binds.modeSwitch[name];
      });
      await persistProfile();
      binds = await api.binds(profile);
      toggleKey = binds.toggleBinds ?? "";
      if (modeEditOriginal === name) resetModeForm();
      notice = `Mode “${name}” removed.`;
    });
  }

  async function addCustomBind() {
    if (!customKey.trim()) return;
    await guard(async () => {
      let value: any = customValue;
      try {
        value = JSON.parse(customValue);
      } catch {
        value = customValue;
      }
      binds = await api.bindsSet(profile, "custom", customKey.trim(), value);
      notice = "Custom bind saved.";
      customKey = "";
      customValue = "";
    });
  }

  async function removeBind(kind: string, key: string) {
    await guard(async () => {
      binds = await api.bindsRemove(profile, kind, key);
    });
  }

  // Monitors --------------------------------------------------------------
  type MonitorLayoutState = "start" | "restore";
  interface EditorOutput {
    mode?: string;
    position?: string;
    scale?: number;
    connected?: boolean;
  }
  interface EditorBox {
    name: string;
    x: number;
    y: number;
    width: number;
    height: number;
    mode: string;
    scale: number;
    connected: boolean;
    inLayout: boolean;
    modes: string[];
  }

  let monitorData: any = null;
  let monitorConfig: any = null;
  let monitorJson = "";
  let monitorMessage = "";
  let editorState: MonitorLayoutState = "start";
  let editorLayouts: Record<MonitorLayoutState, Record<string, EditorOutput>> = {
    start: {},
    restore: {},
  };
  let editorSelected: string | null = null;
  let editorDirty = false;
  let snapEnabled = localStorage.getItem("hyprmcsr.snap") !== "0";
  let editorDragging: {
    name: string;
    startClientX: number;
    startClientY: number;
    origX: number;
    origY: number;
    width: number;
    height: number;
    scale: number;
  } | null = null;
  let editorDragBounds = { x: 0, y: 0, w: 1, h: 1 };

  function syncMonitorJson() {
    monitorJson = JSON.stringify(monitorConfig ?? {}, null, 2);
  }

  function cloneLayout(
    layout: Record<string, EditorOutput> | undefined,
  ): Record<string, EditorOutput> {
    return JSON.parse(JSON.stringify(layout ?? {}));
  }

  function applyMonitorData(data: any) {
    monitorData = data;
    monitorConfig = {
      ...(data.defaults ?? {}),
      ...(data.config ?? {}),
    };
    syncMonitorJson();
    const layouts = data.layouts ?? {};
    editorLayouts = {
      start: cloneLayout(layouts.start),
      restore: cloneLayout(layouts.restore),
    };
    editorDirty = false;
    if (
      editorSelected &&
      !editorLayouts[editorState][editorSelected] &&
      !(data.monitors ?? []).some((monitor: any) => monitor.name === editorSelected)
    ) {
      editorSelected = null;
    }
    monitorMessage = data.error ? `Hyprland: ${data.error}` : "";
  }

  async function loadMonitors() {
    await guard(async () => {
      applyMonitorData(await api.monitorsGet(profile));
    });
  }

  async function saveMonitors(silent = false) {
    if (!monitorConfig) return;
    await guard(async () => {
      await api.monitorsSet(profile, monitorConfig);
      applyMonitorData(await api.monitorsGet(profile));
      if (!silent) notice = "Monitor configuration saved.";
    });
  }

  async function setMonitorEnabled(value: boolean) {
    if (!monitorConfig) return;
    monitorConfig = { ...monitorConfig, enabled: value };
    syncMonitorJson();
    await saveMonitors(true);
    notice = value ? "Monitors enabled for sessions." : "Monitors disabled for sessions.";
  }

  function setMonitorField(field: string, value: any) {
    if (!monitorConfig) return;
    monitorConfig = { ...monitorConfig, [field]: value };
    syncMonitorJson();
  }

  async function applyMonitorsNow() {
    await guard(async () => {
      await api.monitorsSet(profile, monitorConfig);
      const report = await api.monitorsApply(profile);
      const warnings = report.warnings ?? [];
      monitorMessage = warnings.length
        ? warnings.join(" · ")
        : `${report.applied?.length ?? 0} monitors applied.`;
      notice = "Monitor layout applied.";
      applyMonitorData(await api.monitorsGet(profile));
    });
  }

  async function restoreMonitorsNow() {
    await guard(async () => {
      const report = await api.monitorsRestore(profile);
      const warnings = report.warnings ?? [];
      monitorMessage = warnings.length
        ? warnings.join(" · ")
        : `${report.applied?.length ?? 0} monitors restored.`;
      notice = "Monitor layout restored.";
      applyMonitorData(await api.monitorsGet(profile));
    });
  }

  function applyMonitorJson() {
    try {
      const parsed = JSON.parse(monitorJson);
      monitorConfig = parsed;
      monitorMessage = "JSON applied. Save to write it.";
    } catch (e) {
      monitorMessage = `Invalid JSON: ${e instanceof Error ? e.message : String(e)}`;
    }
  }

  function setEditorState(state: MonitorLayoutState) {
    editorState = state;
    editorDragging = null;
  }

  function stripLayout(layout: Record<string, EditorOutput>) {
    const outputs: Record<string, any> = {};
    for (const [name, value] of Object.entries(layout)) {
      const output: Record<string, any> = {};
      if (value.mode?.trim()) output.mode = value.mode.trim();
      if (value.position?.trim()) output.position = value.position.trim();
      if (value.scale && Number.isFinite(value.scale)) output.scale = value.scale;
      outputs[name] = output;
    }
    return outputs;
  }

  function syncEditorToConfig() {
    if (!monitorConfig) return;
    const start = stripLayout(editorLayouts.start);
    const restore = stripLayout(editorLayouts.restore);
    monitorConfig = {
      ...monitorConfig,
      startLayout: Object.keys(start).length ? { outputs: start } : null,
      restoreLayout: Object.keys(restore).length ? { outputs: restore } : null,
    };
    syncMonitorJson();
  }

  function updateEditorOutput(name: string, patch: EditorOutput) {
    const layout = { ...(editorLayouts[editorState] ?? {}) };
    layout[name] = { ...(layout[name] ?? {}), ...patch };
    editorLayouts = { ...editorLayouts, [editorState]: layout };
    editorSelected = name;
    editorDirty = true;
    syncEditorToConfig();
  }

  function parsePosition(value: string): { x: number; y: number } {
    const [x, y] = value.split("x");
    return { x: Number(x) || 0, y: Number(y) || 0 };
  }

  function parseModeSize(value: string): [number, number] | null {
    const size = value.split("@")[0];
    const [width, height] = size.split("x");
    const w = Number(width);
    const h = Number(height);
    return Number.isFinite(w) && Number.isFinite(h) && w > 0 && h > 0 ? [w, h] : null;
  }

  function setSnapEnabled(value: boolean) {
    snapEnabled = value;
    localStorage.setItem("hyprmcsr.snap", value ? "1" : "0");
  }

  function snapDragPosition(
    name: string,
    rawX: number,
    rawY: number,
    width: number,
    height: number,
    useSnap: boolean,
  ): { x: number; y: number } {
    if (!useSnap) {
      return { x: Math.round(rawX), y: Math.round(rawY) };
    }
    const grid = 10;
    const threshold = Math.max(20, Math.min(width, height) * 0.02);
    const others = editorBoxes.filter((box) => box.name !== name);
    const xEdges = [0];
    const yEdges = [0];
    for (const box of others) {
      xEdges.push(box.x, box.x + box.width);
      yEdges.push(box.y, box.y + box.height);
    }

    let x = Math.round(rawX / grid) * grid;
    let bestX = threshold;
    for (const target of xEdges) {
      for (const offset of [0, width]) {
        const candidate = target - offset;
        const distance = Math.abs(candidate - rawX);
        if (distance < bestX) {
          bestX = distance;
          x = candidate;
        }
      }
    }

    let y = Math.round(rawY / grid) * grid;
    let bestY = threshold;
    for (const target of yEdges) {
      for (const offset of [0, height]) {
        const candidate = target - offset;
        const distance = Math.abs(candidate - rawY);
        if (distance < bestY) {
          bestY = distance;
          y = candidate;
        }
      }
    }
    return { x: Math.round(x), y: Math.round(y) };
  }

  function buildEditorBoxes(
    layout: Record<string, EditorOutput>,
    monitors: any[],
  ): EditorBox[] {
    const names = Array.from(
      new Set([...Object.keys(layout ?? {}), ...monitors.map((monitor) => monitor.name)]),
    );
    return names.map((name) => {
      const monitor = monitors.find((entry) => entry.name === name);
      const entry = layout?.[name];
      const mode = entry?.mode || monitor?.mode || "1920x1080";
      const scale = Number(entry?.scale ?? monitor?.scale ?? 1) || 1;
      const position = parsePosition(
        entry?.position ?? (monitor ? `${monitor.x}x${monitor.y}` : "0x0"),
      );
      const size = parseModeSize(mode) ?? [
        Number(monitor?.width ?? 1920),
        Number(monitor?.height ?? 1080),
      ];
      return {
        name,
        x: position.x,
        y: position.y,
        width: size[0] / scale,
        height: size[1] / scale,
        mode,
        scale,
        connected: monitor ? !monitor.disabled : Boolean(entry?.connected),
        inLayout: Boolean(entry),
        modes: Array.from(
          new Set([...(monitor?.availableModes ?? []), mode].filter(Boolean)),
        ),
      };
    });
  }

  function boundsFor(boxes: EditorBox[]) {
    if (!boxes.length) return { x: 0, y: 0, w: 1920, h: 1080 };
    const minX = Math.min(...boxes.map((box) => box.x));
    const minY = Math.min(...boxes.map((box) => box.y));
    const maxX = Math.max(...boxes.map((box) => box.x + box.width));
    const maxY = Math.max(...boxes.map((box) => box.y + box.height));
    const pad = Math.max(80, Math.max(maxX - minX, maxY - minY) * 0.08);
    return {
      x: minX - pad,
      y: minY - pad,
      w: Math.max(1, maxX - minX + pad * 2),
      h: Math.max(1, maxY - minY + pad * 2),
    };
  }

  function startEditorDrag(event: PointerEvent, box: EditorBox) {
    event.preventDefault();
    editorSelected = box.name;
    editorDragBounds = editorBounds;
    const target = event.currentTarget as SVGGraphicsElement;
    const svg = target.ownerSVGElement;
    if (!svg) return;
    const rect = svg.getBoundingClientRect();
    const scale = Math.min(
      rect.width / editorDragBounds.w,
      rect.height / editorDragBounds.h,
    );
    editorDragging = {
      name: box.name,
      startClientX: event.clientX,
      startClientY: event.clientY,
      origX: box.x,
      origY: box.y,
      width: box.width,
      height: box.height,
      scale: scale || 1,
    };
    target.setPointerCapture?.(event.pointerId);
  }

  function moveEditorDrag(event: PointerEvent) {
    if (!editorDragging) return;
    event.preventDefault();
    const dx = (event.clientX - editorDragging.startClientX) / editorDragging.scale;
    const dy = (event.clientY - editorDragging.startClientY) / editorDragging.scale;
    const position = snapDragPosition(
      editorDragging.name,
      editorDragging.origX + dx,
      editorDragging.origY + dy,
      editorDragging.width,
      editorDragging.height,
      snapEnabled && !event.shiftKey,
    );
    updateEditorOutput(editorDragging.name, {
      position: `${position.x}x${position.y}`,
    });
  }

  function endEditorDrag() {
    editorDragging = null;
  }

  function captureCurrentLayout() {
    const outputs: Record<string, EditorOutput> = {};
    for (const monitor of monitorOptions) {
      outputs[monitor.name] = {
        mode: monitor.mode,
        position: `${monitor.x}x${monitor.y}`,
        scale: monitor.scale,
        connected: !monitor.disabled,
      };
    }
    editorLayouts = { ...editorLayouts, [editorState]: outputs };
    editorSelected = monitorOptions[0]?.name ?? null;
    editorDirty = true;
    syncEditorToConfig();
  }

  async function resetEditorLayouts() {
    await guard(async () => {
      const next = { ...(monitorConfig ?? {}) };
      delete next.startLayout;
      delete next.restoreLayout;
      monitorConfig = next;
      syncMonitorJson();
      await api.monitorsSet(profile, next);
      applyMonitorData(await api.monitorsGet(profile));
      notice = "Layout editor reset to the automatic primary/secondary layout.";
    });
  }

  function setSelectedPosition(axis: "x" | "y", value: number) {
    if (!selectedBox) return;
    const position =
      axis === "x"
        ? `${Math.round(value)}x${Math.round(selectedBox.y)}`
        : `${Math.round(selectedBox.x)}x${Math.round(value)}`;
    updateEditorOutput(selectedBox.name, { position });
  }

  $: monitorOptions = monitorData?.monitors ?? [];
  $: savedMonitor = monitorData?.saved ?? null;
  $: editorBoxes = buildEditorBoxes(editorLayouts[editorState] ?? {}, monitorOptions);
  $: editorBounds = boundsFor(editorBoxes);
  $: viewBounds = editorDragging ? editorDragBounds : editorBounds;
  $: editorViewBox = `${viewBounds.x} ${viewBounds.y} ${viewBounds.w} ${viewBounds.h}`;
  $: editorFont = Math.max(28, Math.min(viewBounds.w, viewBounds.h) * 0.045);
  $: selectedBox = editorSelected
    ? editorBoxes.find((box) => box.name === editorSelected) ?? null
    : null;

  // Tools -----------------------------------------------------------------
  let installedJars: string[] = [];
  let repoFormName = "";
  let repoFormSlug = "";
  let repoEditOriginal: string | null = null;

  async function loadTools() {
    await guard(async () => {
      const result = await api.jarsList(profile);
      repos = result.repositories ?? {};
      installedJars = result.installed ?? [];
    });
  }

  function resetRepoForm() {
    repoEditOriginal = null;
    repoFormName = "";
    repoFormSlug = "";
  }

  function editRepository(name: string, repository: string) {
    repoEditOriginal = name;
    repoFormName = name;
    repoFormSlug = repository;
  }

  async function saveRepository() {
    const name = repoFormName.trim();
    const repository = repoFormSlug.trim();
    if (!/^[A-Za-z0-9._-]+$/.test(name)) {
      error =
        "Invalid repository name. Use letters, numbers, dots, underscores and hyphens.";
      return;
    }
    if (!/^[A-Za-z0-9._-]+\/[A-Za-z0-9._-]+$/.test(repository)) {
      error = "Invalid GitHub repository. Expected owner/repo.";
      return;
    }
    const original = repoEditOriginal;
    await guard(async () => {
      if (original) {
        await api.repositoriesUpdate(profile, original, name, repository);
      } else {
        await api.repositoriesAdd(profile, name, repository);
      }
      const result = await api.jarsList(profile);
      repos = result.repositories ?? {};
      installedJars = result.installed ?? [];
      resetRepoForm();
      notice = original
        ? `Repository “${name}” updated.`
        : `Repository “${name}” added.`;
    });
  }

  async function removeRepository(name: string) {
    if (!confirm(`Delete repository “${name}”?`)) return;
    await guard(async () => {
      await api.repositoriesRemove(profile, name);
      const result = await api.jarsList(profile);
      repos = result.repositories ?? {};
      installedJars = result.installed ?? [];
      if (repoEditOriginal === name) resetRepoForm();
      notice = `Repository “${name}” removed.`;
    });
  }

  async function openExternal(url: string) {
    await guard(async () => {
      await api.openUrl(url);
    });
  }

  // Settings --------------------------------------------------------------
  let depsReport: any = null;
  let audioState: any = null;
  let audioTarget = "";
  let worldRegex = "^Random Speedrun ";
  let worldKeep = 50;
  let logText = "";
  let versionInfo: any = null;

  function findWorldCleanup(commands: any[]) {
    for (const entry of commands) {
      const command = commandText(entry);
      if (!/delete-old-worlds/i.test(command)) continue;
      if (!/(?:\$HYPRMCSR|hyprmcsr)/i.test(command)) continue;
      const match = command.match(
        /delete-old-worlds\s+(?:"((?:[^"\\]|\\.)*)"|'([^']*)'|(\S+))\s+(\d+)/i,
      );
      if (!match) continue;
      return {
        command,
        regex: match[1] ?? match[2] ?? match[3] ?? "",
        keep: Number(match[4]),
      };
    }
    return null;
  }

  function shellDoubleQuote(value: string): string {
    return value.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
  }

  function worldCleanupCommand(): string {
    const regex = worldRegex.trim() || ".*";
    const keep = Math.max(0, Math.floor(Number(worldKeep) || 0));
    return `$HYPRMCSR delete-old-worlds "${shellDoubleQuote(regex)}" ${keep}`;
  }

  function withoutWorldCleanup(commands: any[]): any[] {
    return commands.filter((entry) => {
      const command = commandText(entry);
      if (!/delete-old-worlds/i.test(command)) return true;
      if (!/(?:\$HYPRMCSR|hyprmcsr)/i.test(command)) return true;
      return false;
    });
  }

  async function setWorldCleanup(enabled: boolean) {
    await guard(async () => {
      updateConfig((config) => {
        config.onDestroy = withoutWorldCleanup(config.onDestroy ?? []);
        if (enabled) config.onDestroy.push(worldCleanupCommand());
      });
      await persistProfile();
      notice = enabled
        ? "World cleanup enabled for session end."
        : "World cleanup disabled.";
    });
  }

  async function saveWorldCleanupSettings() {
    await guard(async () => {
      updateConfig((config) => {
        config.onDestroy = withoutWorldCleanup(config.onDestroy ?? []);
        if (worldCleanupEnabled) config.onDestroy.push(worldCleanupCommand());
      });
      await persistProfile();
      notice = worldCleanupEnabled
        ? "World cleanup settings saved."
        : "Cleanup settings saved (automatic cleanup is off).";
    });
  }

  $: worldCleanup = findWorldCleanup(profileConfig?.onDestroy ?? []);
  $: worldCleanupEnabled = worldCleanup !== null;
  $: if (worldCleanup) {
    worldRegex = worldCleanup.regex;
    worldKeep = worldCleanup.keep;
  }

  async function loadSettings() {
    await guard(async () => {
      depsReport = await api.deps(profile);
      audioState = await api.audioStatus(profile);
      versionInfo = await api.version();
      audioTarget = audioState?.target ?? "";
      logText = (await api.logTail(profile, "daemon.log", 80)).lines?.join("\n") ?? "";
    });
  }

  async function enableAudio() {
    await guard(async () => {
      audioState = await api.audioEnable(profile, audioTarget || undefined);
      notice = "Audio splitter enabled.";
    });
  }

  async function disableAudio() {
    await guard(async () => {
      audioState = await api.audioDisable(profile);
      notice = "Audio splitter disabled.";
    });
  }

  async function deleteWorlds() {
    await guard(async () => {
      const result = await api.worldsDelete(profile, worldRegex, Number(worldKeep));
      notice = `${result.deleted?.length ?? 0} worlds deleted.`;
    });
  }
</script>

<div class="shell">
  <header>
    <div class="brand">
      <strong>hyprmcsr</strong>
      <span class="muted">Minecraft speedrunning for Hyprland</span>
    </div>
    <div class="header-actions">
      <label class="profile-select">
        <span>Profile</span>
        <select value={profile} on:change={selectProfile}>
          {#each profiles as entry}
            <option value={entry.name}>
              {entry.name}{entry.isDefault ? " · default" : ""}{entry.valid ? "" : " · invalid"}
            </option>
          {/each}
        </select>
      </label>
      <div class="advanced-toggle">
        <Switch
          checked={advanced}
          label="Advanced"
          hint={advanced ? "Expert view active" : "Simple view"}
          on:change={(event) => setAdvanced(event.detail)}
        />
      </div>
    </div>
  </header>

  <nav aria-label="Sections">
    {#each tabs as item}
      <button class:active={tab === item.id} on:click={() => setTab(item.id)}>
        {item.label}
      </button>
    {/each}
  </nav>

  {#if error}
    <div class="banner error">
      <span>{error}</span>
      <button class="banner-close" on:click={() => (error = "")} aria-label="Close">×</button>
    </div>
  {/if}
  {#if notice}
    <div class="banner notice">
      <span>{notice}</span>
      <button class="banner-close" on:click={() => (notice = "")} aria-label="Close">×</button>
    </div>
  {/if}

  <main>
    {#if loading}
      <p class="muted">Loading…</p>
    {/if}

    {#if tab === "dashboard"}
      <section class="stack">
        <div class="hero card">
          <div>
            <span class="eyebrow">Current session</span>
            <h1>
              <span class="status-dot" class:live={sessionRunning}></span>
              {sessionLabel(sessionStatus)}
            </h1>
            <p class="muted">
              Profile <strong>{profile}</strong>
              {#if status?.mode} · mode <strong>{status.mode}</strong>{/if}
              {#if status?.bindsEnabled} · Binds active{/if}
            </p>
          </div>
          <div class="row wrap">
            <button class="primary" disabled={busy || sessionRunning} on:click={startSession}>
              Start session
            </button>
            <button disabled={busy || !sessionRunning} on:click={stopSession}>
              Stop session
            </button>
          </div>
        </div>

        <div class="grid">
          <div class="card">
            <h2>Live status</h2>
            <div class="status-grid">
              <div class="status-tile">
                <span class="muted">State</span>
                <strong>{stateLabel(liveSource)}</strong>
              </div>
              <div class="status-tile">
                <span class="muted">World</span>
                <strong class="mono small">{status?.liveState?.world ?? "—"}</strong>
              </div>
              <div class="status-tile">
                <span class="muted">Screen</span>
                <strong class="mono small">{status?.liveState?.screen ?? "—"}</strong>
              </div>
              <div class="status-tile">
                <span class="muted">Mode</span>
                <strong>{status?.mode || "—"}</strong>
              </div>
              <div class="status-tile">
                <span class="muted">Binds</span>
                <strong>{status?.bindsEnabled ? "Aktiv" : "Inaktiv"}</strong>
              </div>
              <div class="status-tile">
                <span class="muted">Observer</span>
                <strong>{observerRunning ? "Running" : "Stopped"}</strong>
              </div>
            </div>
            <dl class="compact">
              <dt>Window</dt>
              <dd class="mono small">{status?.window?.address ?? "not detected"}</dd>
              <dt>Minecraft</dt>
              <dd class="mono small">{status?.minecraftRoot ?? "not set"}</dd>
            </dl>
            <p class="help">
              Modes are switched exclusively with Hyprland hotkeys. This UI only
              starts and stops the session.
            </p>
          </div>

          <div class="card">
            <h2>Quick access</h2>
            <div class="quick-links">
              <button on:click={() => setTab("profile")}>Set up profile</button>
              <button on:click={() => setTab("modes")}>Edit modes</button>
              <button on:click={() => setTab("programs")}>Manage programs</button>
              <button on:click={() => setTab("monitors")}>Monitors</button>
              <button on:click={() => setTab("tools")}>Tools & Repos</button>
            </div>
            <p class="help">
              Create new profiles in the <strong>Profile</strong> section. Everything complex
              (mode sizes, raw commands, JSON) is hidden behind the
              <strong>Advanced</strong> switch.
            </p>
          </div>
        </div>

        {#if advanced}
          <details class="card tech-details">
            <summary>Technical live raw data</summary>
            <pre class="mono small">{JSON.stringify(state?.liveState ?? {}, null, 2)}</pre>
            <pre class="mono small">{state?.raw ?? "no state file"}</pre>
          </details>
        {/if}
      </section>
    {/if}

    {#if tab === "profile"}
      <section class="stack">
        <div class="card">
          <div class="card-head">
            <div>
              <h2>Profile</h2>
              <p class="muted small">
                Choose a profile or create a new one with the wizard in a few steps.
              </p>
            </div>
            <button class="primary" on:click={openWizard}>+ New profile</button>
          </div>
          {#if profiles.length}
            <ul class="list">
              {#each profiles as entry}
                <li class:current={entry.name === profile}>
                  <span>
                    <strong>{entry.name}</strong>
                    {#if entry.isDefault}<span class="badge">default</span>{/if}
                    {#if !entry.valid}<span class="badge danger">invalid</span>{/if}
                  </span>
                  <span class="row">
                    {#if entry.name !== profile}
                      <button class="tiny" on:click={() => chooseProfile(entry.name)}>Select</button>
                    {/if}
                  </span>
                </li>
              {/each}
            </ul>
          {:else}
            <div class="empty">
              <strong>No profile yet</strong>
              <span class="muted">Use “New profile” to create your first profile.</span>
            </div>
          {/if}
          <div class="row wrap">
            <button on:click={duplicateProfile}>Duplicate current profile</button>
            <button on:click={setDefaultProfile}>Set as default</button>
            <button class="danger" on:click={deleteProfile}>Delete current profile</button>
          </div>
          <p class="help">The active profile cannot be deleted. Switch profiles first.</p>
        </div>

        <div class="card">
          <h2>Minecraft &amp; PrismLauncher</h2>
          <p class="muted small">
            The essential settings for starting. Everything else is in
            Advanced mode.
          </p>
          {#if profileConfig}
            <div class="form-grid">
              <label class="field">
                <span>PrismLauncher instance</span>
                <select
                  value={profileConfig.minecraft?.prismLauncher?.instanceId ?? ""}
                  on:change={(event) => configString("minecraft.prismLauncher.instanceId", (event.currentTarget as HTMLSelectElement).value)}
                >
                  <option value="">No instance</option>
                  {#each instances as instance}
                    <option value={instance.id}>
                      {instance.id}{instance.hasHermes ? " · Hermes" : ""}
                    </option>
                  {/each}
                  {#if profileConfig.minecraft?.prismLauncher?.instanceId && !instances.some((instance) => instance.id === profileConfig.minecraft.prismLauncher.instanceId)}
                    <option value={profileConfig.minecraft.prismLauncher.instanceId}>
                      {profileConfig.minecraft.prismLauncher.instanceId} · not found
                    </option>
                  {/if}
                </select>
                <span class="help">PrismLauncher data: {instancesPrefix || "not detected"}</span>
              </label>
            </div>

            <div class="switch-list">
              <Switch
                checked={Boolean(profileConfig.minecraft?.prismLauncher?.flatpak)}
                label="PrismLauncher is installed as a Flatpak"
                hint="Enable if PrismLauncher runs via Flatpak."
                on:change={(event) => configBool("minecraft.prismLauncher.flatpak", event.detail)}
              />
              <Switch
                checked={profileConfig.minecraft?.observeState?.enabled ?? true}
                label="Observe Hermes/Minecraft state"
                hint="Detects world, loading screen and wall automatically."
                on:change={(event) => configBool("minecraft.observeState.enabled", event.detail)}
              />
              <Switch
                checked={Boolean(profileConfig.minecraft?.prismLauncher?.autoLaunch)}
                label="Start Minecraft automatically with the session"
                hint="Starts the selected instance via PrismLauncher."
                on:change={(event) => configBool("minecraft.prismLauncher.autoLaunch", event.detail)}
              />
              <Switch
                checked={Boolean(profileConfig.minecraft?.prismLauncher?.autoReplaceWrapperCommand?.enabled)}
                label="Configure the PrismLauncher wrapper automatically"
                hint="Writes the hyprmcsr wrapper into the instance."
                on:change={(event) => configBool("minecraft.prismLauncher.autoReplaceWrapperCommand.enabled", event.detail)}
              />
            </div>

            <div class="row wrap">
              <button class="primary" disabled={busy} on:click={saveProfile}>Save profile</button>
              <button disabled={busy} on:click={loadProfileEditor}>Reload</button>
              <button disabled={busy} on:click={() => setTab("modes")}>Edit modes</button>
            </div>
          {:else if profiles.length === 0}
            <div class="empty">
              <strong>No profile configured yet</strong>
              <span class="muted">Create a profile first, then the settings will appear here.</span>
              <button class="primary" on:click={openWizard}>Open profile wizard</button>
            </div>
          {:else}
            <p class="muted">Loading profile…</p>
          {/if}
        </div>

        {#if advanced}
          <div class="advanced-head">
            <span class="badge accent">Advanced view</span>
            <h2>Expert settings</h2>
            <p class="muted small">
              These fields change the profile directly. Unknown JSON fields are preserved;
              nothing is written until “Save profile” or “Save JSON”.
            </p>
          </div>

          {#if profileConfig}
            {#if deprecatedNotes.length || profileWarnings.length}
              <div class="card warning">
                <h2>Warnings &amp; deprecated fields</h2>
                <ul>
                  {#each profileWarnings as warning}
                    <li>{warning}</li>
                  {/each}
                  {#each deprecatedNotes as note}
                    <li>{note} Deprecated fields are never created again.</li>
                  {/each}
                </ul>
              </div>
            {/if}

            <div class="card">
              <h2>Paths, wrapper &amp; session behavior</h2>
              <div class="form-grid">
                <label class="field">
                  <span>stateDir</span>
                  <input
                    value={pathValue(profileConfig, "stateDir") ?? ""}
                    placeholder="empty = default"
                    on:input={(event) => configString("stateDir", (event.currentTarget as HTMLInputElement).value)}
                  />
                  <span class="help">Storage for session files.</span>
                </label>
                <label class="field">
                  <span>downloadRoot</span>
                  <input
                    value={pathValue(profileConfig, "downloadRoot") ?? ""}
                    placeholder="empty = default"
                    on:input={(event) => configString("downloadRoot", (event.currentTarget as HTMLInputElement).value)}
                  />
                  <span class="help">Destination for downloaded JARs.</span>
                </label>
                <label class="field">
                  <span>prismPrefix</span>
                  <input
                    value={pathValue(profileConfig, "minecraft.prismLauncher.prismPrefix") ?? ""}
                    placeholder="empty = automatic"
                    on:input={(event) => configString("minecraft.prismLauncher.prismPrefix", (event.currentTarget as HTMLInputElement).value)}
                  />
                  <span class="help">Path to the PrismLauncher data directory (highest priority).</span>
                </label>
                <label class="field">
                  <span>innerCommand</span>
                  <input
                    value={pathValue(profileConfig, "minecraft.prismLauncher.autoReplaceWrapperCommand.innerCommand") ?? ""}
                    placeholder="e.g. obs-gamecapture"
                    on:input={(event) => configString("minecraft.prismLauncher.autoReplaceWrapperCommand.innerCommand", (event.currentTarget as HTMLInputElement).value)}
                  />
                  <span class="help">Command the wrapper runs before Minecraft.</span>
                </label>
                <label class="field">
                  <span>instanceIdScript</span>
                  <input
                    value={pathValue(profileConfig, "minecraft.prismLauncher.instanceIdScript") ?? ""}
                    placeholder="optional, e.g. echo $PROFILE"
                    on:input={(event) => configString("minecraft.prismLauncher.instanceIdScript", (event.currentTarget as HTMLInputElement).value)}
                  />
                  <span class="help">Takes precedence over instanceId.</span>
                </label>
              </div>
              <div class="switch-list">
                <Switch
                  checked={Boolean(profileConfig.requireSudo)}
                  label="Require sudo for the session"
                  hint="Asks for sudo before starting."
                  on:change={(event) => configBool("requireSudo", event.detail)}
                />
                <Switch
                  checked={profileConfig.autoDestroyOnExit ?? true}
                  label="Automatically tear down the session when the foreground run exits"
                  hint="autoDestroyOnExit; enabled by default."
                  on:change={(event) => configBool("autoDestroyOnExit", event.detail)}
                />
              </div>
              <div class="row wrap">
                <button class="primary" disabled={busy} on:click={saveProfile}>Save profile</button>
                <button disabled={busy} on:click={loadProfileEditor}>Reload</button>
              </div>
            </div>

            <div class="card">
              <h2>Modes (modeSwitch)</h2>
              <p class="muted small">
                Sizes, sensitivity and onEnter/onExit hooks. Mode names must match the
                hotkeys. There are no built-in size presets.
              </p>
              <textarea class="json" bind:value={modeSwitchJson} spellcheck="false"></textarea>
              <div class="row wrap">
                <button on:click={applyModeSwitch}>Apply to editor</button>
                <button class="primary" disabled={busy} on:click={saveProfile}>Save profile</button>
              </div>
              {#if rawMessage}<p class="help">{rawMessage}</p>{/if}
            </div>

            <div class="card">
              <h2>Raw commands</h2>
              <p class="muted small">
                onStart / onDestroy / onToggleBinds as JSON arrays. An entry is either
                a string or <span class="mono">{`{ "if": "...", "exec": "..." }`}</span>.
              </p>
              <label class="field">
                <span>onStart</span>
                <textarea class="json hooks" bind:value={onStartJson} spellcheck="false"></textarea>
              </label>
              <div class="row wrap">
                <button on:click={() => applyRawArray("onStart", onStartJson)}>Apply onStart</button>
              </div>
              <label class="field">
                <span>onDestroy</span>
                <textarea class="json hooks" bind:value={onDestroyJson} spellcheck="false"></textarea>
              </label>
              <div class="row wrap">
                <button on:click={() => applyRawArray("onDestroy", onDestroyJson)}>Apply onDestroy</button>
              </div>
              <label class="field">
                <span>onToggleBinds</span>
                <textarea class="json hooks" bind:value={onToggleBindsJson} spellcheck="false"></textarea>
              </label>
              <div class="row wrap">
                <button on:click={() => applyRawArray("onToggleBinds", onToggleBindsJson)}>Apply onToggleBinds</button>
                <button class="primary" disabled={busy} on:click={saveProfile}>Save profile</button>
              </div>
            </div>

            <div class="card">
              <h2>Full profile JSON</h2>
              <p class="muted small">
                All fields including unknown keys. Validated before writing and replaced
                atomically. “Validate” checks the editor content, not the file.
              </p>
              <textarea class="json tall" bind:value={advJson} spellcheck="false"></textarea>
              <div class="row wrap">
                <button on:click={applyAdvJson}>Apply</button>
                <button on:click={validateEditorJson}>Validate</button>
                <button class="primary" disabled={busy} on:click={saveAdv}>Save JSON</button>
                <button disabled={busy} on:click={loadProfileEditor}>Reload</button>
              </div>
              {#if advMessage}<p class="help">{advMessage}</p>{/if}
            </div>
          {/if}
        {:else}
          <div class="card muted-card">
            <h2>Advanced is hidden</h2>
            <p>
              Mode sizes, sensitivity, OBS/custom commands, raw commands, paths,
              requireSudo and autoDestroyOnExit are available after enabling the
              <strong>Advanced</strong> switch in the top right.
            </p>
          </div>
        {/if}
      </section>
    {/if}

    {#if tab === "programs"}
      <section class="stack">
        <div class="card">
          <h2>run-jar programs</h2>
          <p class="muted small">
            Programs from <span class="mono">repositories.json</span> started with
            <span class="mono">hyprmcsr run-jar</span>. Click a row to enable or disable it.
            Enabled rows are green.
          </p>
          {#if runJarPrograms.length}
            <div class="runjar-list">
              {#each runJarPrograms as program}
                <button
                  class="runjar-item"
                  class:enabled={program.enabled}
                  disabled={busy}
                  aria-pressed={program.enabled}
                  on:click={() => toggleRunJar(program)}
                >
                  <span class="runjar-main">
                    <strong>{program.name}</strong>
                    <span class="runjar-meta">
                      {#if program.repository}
                        <span class="mono small">{program.repository}</span>
                      {:else}
                        <span class="muted small">configured run-jar command</span>
                      {/if}
                    </span>
                  </span>
                  <span class="runjar-state">{program.enabled ? "Enabled" : "Disabled"}</span>
                </button>
              {/each}
            </div>
          {:else if profiles.length === 0}
            <div class="empty">
              <strong>No profile yet</strong>
              <span class="muted">Create a profile first to manage run-jar programs.</span>
            </div>
          {:else if !profileConfig}
            <p class="muted">Loading profile…</p>
          {:else}
            <div class="empty">
              <strong>No run-jar programs</strong>
              <span class="muted">
                Add repositories under Tools &amp; Repos or configure run-jar commands in
                Advanced.
              </span>
            </div>
          {/if}
          <p class="help">
            Toggling writes <span class="mono">$HYPRMCSR run-jar &lt;name&gt;</span> to
            <span class="mono">onStart</span>. Other commands, conditional commands and PID
            handling are hidden behind <strong>Advanced</strong>.
          </p>
        </div>

        {#if advanced}
          <div class="advanced-head">
            <span class="badge accent">Advanced view</span>
            <h2>Raw programs &amp; commands</h2>
            <p class="muted small">
              All onStart entries and the free-form program editor. PID handling and
              conditional commands live here.
            </p>
          </div>

          <div class="card">
            <h2>All onStart entries</h2>
            {#if profileConfig}
              {#if programRows.length}
                <ul class="list">
                  {#each programRows as row}
                    <li>
                      <span class="program-text">
                        <span class="mono small">{row.command}</span>
                        {#if row.pid}<span class="badge">PID {row.pid}</span>{/if}
                      </span>
                      <button class="tiny danger" disabled={busy} on:click={() => removeProgram(row)}>Remove</button>
                    </li>
                  {/each}
                </ul>
              {:else}
                <div class="empty">
                  <strong>No programs yet</strong>
                  <span class="muted">Add a raw program below, e.g. Kanata.</span>
                </div>
              {/if}
              {#if hiddenCommandCount}
                <p class="help">
                  {hiddenCommandCount} other entry/entries with conditions or raw commands
                  are only editable in the full profile JSON.
                </p>
              {/if}
            {:else}
              <p class="muted">Loading profile…</p>
            {/if}
          </div>

          <div class="card">
            <h2>Add raw program</h2>
            <div class="form-grid">
              <label class="field">
                <span>PID file name</span>
                <input bind:value={programName} placeholder="e.g. kanata" />
                <span class="help">Becomes <span class="mono">{previewSlug}.pid</span>.</span>
              </label>
              <label class="field">
                <span>Command</span>
                <input bind:value={programCommand} placeholder="e.g. kanata --cfg ~/.config/kanata/kanata.kbd" />
                <span class="help">Starts in the background; output goes to the session log.</span>
              </label>
            </div>
            <div class="switch-list">
              <Switch
                bind:checked={programRememberPid}
                label="Remember PID and kill on exit"
                hint="Creates an onStart and matching onDestroy entry."
              />
            </div>
            {#if previewStart}
              <div class="preview">
                <span class="muted small">Preview</span>
                <pre class="mono small">onStart:   {previewStart}</pre>
                {#if previewDestroy}<pre class="mono small">onDestroy: {previewDestroy}</pre>{/if}
              </div>
            {/if}
            <div class="row wrap">
              <button class="primary" disabled={busy} on:click={addProgram}>Add raw program</button>
              <button disabled={busy} on:click={loadProfileEditor}>Reload</button>
            </div>
          </div>
        {:else}
          <div class="card muted-card">
            <h2>Raw programs are hidden</h2>
            <p>
              Free-form commands, conditional commands, PID handling and other onStart
              entries are available after enabling <strong>Advanced</strong>.
            </p>
          </div>
        {/if}
      </section>
    {/if}

    {#if tab === "modes"}
      <section class="stack">
        <div class="card">
          <div class="card-head">
            <div>
              <h2>Modes</h2>
              <p class="muted small">
                Modes for profile <strong>{profile}</strong>. Hotkeys switch modes during a
                session; there are deliberately no mode-switch buttons in the GUI.
              </p>
            </div>
            <button class="primary" disabled={busy} on:click={resetModeForm}>
              + New mode
            </button>
          </div>

          {#if modeRows.length}
            <ul class="list">
              {#each modeRows as row}
                <li>
                  <span class="mode-row-main">
                    <strong>{row.name}</strong>
                    <span class="mode-meta">
                      <span class="mono small">{row.size || "default size"}</span>
                      {#if row.sensitivity}
                        <span class="mono small">sensitivity {row.sensitivity}</span>
                      {/if}
                    </span>
                  </span>
                  <span class="row wrap">
                    <span class="mono small">{row.key || "no hotkey"}</span>
                    <button class="tiny" disabled={busy} on:click={() => editMode(row.name)}>Edit</button>
                    <button class="tiny danger" disabled={busy} on:click={() => deleteMode(row.name)}>Delete</button>
                  </span>
                </li>
              {/each}
            </ul>
          {:else}
            <div class="empty">
              <strong>No modes configured</strong>
              <span class="muted">Add the first mode below.</span>
            </div>
          {/if}
        </div>

        <div class="card">
          <h2>
            {modeEditOriginal
              ? `Edit mode “${modeEditOriginal}”`
              : "Add mode"}
          </h2>
          <div class="form-grid">
            <label class="field">
              <span>Mode name</span>
              <input bind:value={modeFormName} placeholder="e.g. tall" />
              <span class="help">Letters, numbers, dots, underscores, hyphens.</span>
            </label>
            <label class="field">
              <span>Size</span>
              <input bind:value={modeFormSize} placeholder="e.g. 350x750 or fullscreen" />
              <span class="help">WxH in pixels, or fullscreen.</span>
            </label>
            <label class="field">
              <span>Sensitivity (optional)</span>
              <input bind:value={modeFormSensitivity} placeholder="e.g. -0.9" />
              <span class="help">Leave empty to use the default sensitivity.</span>
            </label>
            <label class="field">
              <span>Hotkey</span>
              <div class="row wrap">
                <input bind:value={modeFormKey} placeholder="e.g. ,H" />
                <button on:click={() => startCapture("mode")}>Capture</button>
              </div>
              <span class="help">Optional. The mode is still selectable via CLI/observer.</span>
            </label>
          </div>
          {#if captureTarget === "mode"}<p class="help">{captureMessage}</p>{/if}
          {#if modeConflict}<p class="bad small">Conflict with {modeConflict}</p>{/if}
          <div class="row wrap">
            <button class="primary" disabled={busy} on:click={saveMode}>
              {modeEditOriginal ? "Save mode" : "Add mode"}
            </button>
            {#if modeEditOriginal}
              <button disabled={busy} on:click={resetModeForm}>Cancel</button>
            {/if}
          </div>
          <p class="help">
            Hotkeys are installed as Hyprland binds. onEnter/onExit hooks stay in
            <strong>Profile → Advanced → Modes (modeSwitch)</strong>.
          </p>
        </div>

        <div class="card">
          <h2>Binds toggle hotkey</h2>
          <p class="muted small">
            One hotkey mutes all hyprmcsr binds during the session.
          </p>
          <label class="field">
            <span>Key combination</span>
            <div class="row wrap">
              <input bind:value={toggleKey} placeholder="e.g. ,F9" />
              <button on:click={() => startCapture("toggle")}>Capture</button>
              <button class="primary" disabled={busy} on:click={setToggle}>Save</button>
              <button class="danger" disabled={busy} on:click={removeToggle}>Remove</button>
            </div>
          </label>
          {#if captureTarget === "toggle"}<p class="help">{captureMessage}</p>{/if}
          {#if toggleConflict}<p class="bad small">Conflict with {toggleConflict}</p>{/if}
        </div>

        {#if advanced}
          <div class="advanced-head">
            <span class="badge accent">Advanced view</span>
            <h2>Custom binds &amp; OBS commands</h2>
          </div>
          <div class="card">
            <p class="muted small">
              Custom commands run through an internal wrapper and respect the bind switch.
              Only visible in Advanced mode.
            </p>
            {#if Object.keys(binds.custom ?? {}).length}
              <ul class="list">
                {#each Object.entries(binds.custom ?? {}) as [key, value]}
                  <li>
                    <span><span class="mono">{key}</span> <span class="mono small muted">{JSON.stringify(value)}</span></span>
                    <button class="tiny danger" disabled={busy} on:click={() => removeBind("custom", key)}>Remove</button>
                  </li>
                {/each}
              </ul>
            {:else}
              <p class="muted small">No custom binds configured.</p>
            {/if}
            <div class="form-grid">
              <label class="field">
                <span>Key combination</span>
                <div class="row wrap">
                  <input bind:value={customKey} placeholder="e.g. ,F1" />
                  <button on:click={() => startCapture("custom")}>Capture</button>
                </div>
              </label>
              <label class="field">
                <span>Command or JSON array</span>
                <input bind:value={customValue} placeholder='e.g. ["obs-cli", "item", "show"]' />
              </label>
            </div>
            {#if captureTarget === "custom"}<p class="help">{captureMessage}</p>{/if}
            {#if customConflict}<p class="bad small">Conflict with {customConflict}</p>{/if}
            <button class="primary" disabled={busy} on:click={addCustomBind}>Save custom bind</button>
          </div>
        {:else}
          <div class="card muted-card">
            <h2>Custom binds are hidden</h2>
            <p>Enable <strong>Advanced</strong> to manage free-form commands (e.g. OBS).</p>
          </div>
        {/if}
      </section>
    {/if}

    {#if tab === "monitors"}
      <section class="stack">
        <div class="card">
          <div class="card-head">
            <div>
              <h2>Monitors</h2>
              <p class="muted small">
                Optional session layout: the primary monitor switches to an MCSR mode on
                start, the secondary monitor is aligned, and both are restored on exit.
              </p>
            </div>
            {#if monitorConfig}
              <Switch
                checked={Boolean(monitorConfig.enabled)}
                label="Apply for sessions"
                on:change={(event) => setMonitorEnabled(event.detail)}
              />
            {/if}
          </div>
          {#if monitorData?.error}
            <div class="banner error">{monitorData.error}</div>
          {/if}
          {#if monitorConfig}
            <div class="form-grid">
              <label class="field">
                <span>Primary monitor</span>
                <select
                  value={monitorConfig.primary ?? ""}
                  on:change={(event) => setMonitorField("primary", (event.currentTarget as HTMLSelectElement).value)}
                >
                  {#each monitorOptions as monitor}
                    <option value={monitor.name}>{monitor.name}{monitor.disabled ? " · disabled" : ""}</option>
                  {/each}
                  {#if !monitorOptions.some((monitor: any) => monitor.name === monitorConfig.primary)}
                    <option value={monitorConfig.primary ?? ""}>{monitorConfig.primary ?? "—"} · not connected</option>
                  {/if}
                </select>
              </label>
              <label class="field">
                <span>Secondary monitor</span>
                <select
                  value={monitorConfig.secondary ?? ""}
                  on:change={(event) => setMonitorField("secondary", (event.currentTarget as HTMLSelectElement).value)}
                >
                  {#each monitorOptions as monitor}
                    <option value={monitor.name}>{monitor.name}{monitor.disabled ? " · disabled" : ""}</option>
                  {/each}
                  {#if !monitorOptions.some((monitor: any) => monitor.name === monitorConfig.secondary)}
                    <option value={monitorConfig.secondary ?? ""}>{monitorConfig.secondary ?? "—"} · not connected</option>
                  {/if}
                </select>
              </label>
              <label class="field">
                <span>Start mode (primary monitor)</span>
                <input
                  value={monitorConfig.primaryStartMode ?? ""}
                  placeholder="1920x1080@144"
                  on:input={(event) => setMonitorField("primaryStartMode", (event.currentTarget as HTMLInputElement).value)}
                />
                <span class="help">Format: WxH or WxH@Hz.</span>
              </label>
              <label class="field">
                <span>Restore mode (primary monitor)</span>
                <input
                  value={monitorConfig.primaryRestoreMode ?? ""}
                  placeholder="2560x1440@144"
                  on:input={(event) => setMonitorField("primaryRestoreMode", (event.currentTarget as HTMLInputElement).value)}
                />
              </label>
            </div>

            {#if advanced}
              <div class="form-grid">
                <label class="field">
                  <span>Primary monitor position</span>
                  <input
                    value={monitorConfig.primaryPosition ?? ""}
                    placeholder="2560x0"
                    on:input={(event) => setMonitorField("primaryPosition", (event.currentTarget as HTMLInputElement).value)}
                  />
                </label>
                <label class="field">
                  <span>Primary monitor scale</span>
                  <input
                    type="number"
                    step="0.05"
                    min="0.1"
                    value={monitorConfig.scale ?? 1}
                    on:input={(event) => setMonitorField("scale", Number((event.currentTarget as HTMLInputElement).value))}
                  />
                </label>
              </div>
              <div class="switch-list">
                <Switch
                  checked={monitorConfig.alignSecondary ?? true}
                  label="Align secondary monitor with primary"
                  on:change={(event) => setMonitorField("alignSecondary", event.detail)}
                />
                <Switch
                  checked={monitorConfig.restoreSecondary ?? true}
                  label="Restore secondary monitor position on exit"
                  on:change={(event) => setMonitorField("restoreSecondary", event.detail)}
                />
              </div>
              <label class="field">
                <span>Configuration (JSON)</span>
                <textarea class="json hooks" bind:value={monitorJson} spellcheck="false"></textarea>
              </label>
              <div class="row wrap">
                <button on:click={applyMonitorJson}>Apply JSON</button>
              </div>
            {/if}

            <div class="row wrap">
              <button class="primary" disabled={busy} on:click={() => saveMonitors()}>Save</button>
              <button disabled={busy} on:click={applyMonitorsNow}>Apply layout now</button>
              <button disabled={busy} on:click={restoreMonitorsNow}>Restore layout</button>
              <button disabled={busy} on:click={loadMonitors}>Reload</button>
            </div>
            {#if monitorMessage}<p class="help">{monitorMessage}</p>{/if}
          {:else}
            <p class="muted">Loading monitors…</p>
          {/if}
        </div>

        <div class="card">
          <div class="card-head">
            <div>
              <h2>Layout editor</h2>
              <p class="muted small">
                Drag monitors to arrange them. Edits live in the profile only until you
                save; use “Apply layout now” to test the start layout immediately.
              </p>
            </div>
            <div class="segmented" role="group" aria-label="Layout state">
              <button
                class:active={editorState === "start"}
                on:click={() => setEditorState("start")}
              >
                Start layout
              </button>
              <button
                class:active={editorState === "restore"}
                on:click={() => setEditorState("restore")}
              >
                Restore layout
              </button>
            </div>
          </div>

          {#if editorBoxes.length}
            <svg
              class="monitor-canvas"
              role="application"
              aria-label="Monitor layout editor"
              viewBox={editorViewBox}
              preserveAspectRatio="xMidYMid meet"
              on:pointermove={moveEditorDrag}
              on:pointerup={endEditorDrag}
              on:pointercancel={endEditorDrag}
            >
              {#each editorBoxes as box}
                <g
                  class="monitor-box"
                  class:selected={editorSelected === box.name}
                  class:unconnected={!box.connected}
                  class:unsaved={!box.inLayout}
                  role="button"
                  tabindex="0"
                  aria-label={`${box.name} monitor`}
                  on:pointerdown={(event) => startEditorDrag(event, box)}
                  on:keydown={(event) => {
                    if (event.key === "Enter" || event.key === " ") {
                      event.preventDefault();
                      editorSelected = box.name;
                    }
                  }}
                >
                  <rect
                    x={box.x}
                    y={box.y}
                    width={box.width}
                    height={box.height}
                    rx={Math.max(8, Math.min(box.width, box.height) * 0.03)}
                  />
                  <text
                    x={box.x + box.width / 2}
                    y={box.y + box.height / 2 - editorFont * 0.7}
                    font-size={editorFont}
                    text-anchor="middle"
                    dominant-baseline="middle">{box.name}</text
                  >
                  <text
                    x={box.x + box.width / 2}
                    y={box.y + box.height / 2}
                    font-size={editorFont * 0.72}
                    text-anchor="middle"
                    dominant-baseline="middle">{box.mode}</text
                  >
                  <text
                    x={box.x + box.width / 2}
                    y={box.y + box.height / 2 + editorFont * 0.7}
                    font-size={editorFont * 0.66}
                    text-anchor="middle"
                    dominant-baseline="middle"
                  >
                    {Math.round(box.width)}×{Math.round(box.height)}
                  </text>
                </g>
              {/each}
            </svg>
          {:else}
            <div class="empty">
              <strong>No layout yet</strong>
              <span class="muted">Use “Use current positions” to start from the detected monitors.</span>
            </div>
          {/if}

          <div class="switch-list">
            <Switch
              checked={snapEnabled}
              label="Snap to grid and monitor edges"
              hint="Hold Shift while dragging to move freely."
              on:change={(event) => setSnapEnabled(event.detail)}
            />
          </div>

          <div class="row wrap editor-actions">
            <button disabled={busy} on:click={captureCurrentLayout}>Use current positions</button>
            <button class="primary" disabled={busy || !monitorConfig} on:click={() => saveMonitors()}>
              Save layout
            </button>
            <button disabled={busy} on:click={resetEditorLayouts}>Reset to automatic</button>
            <button disabled={busy} on:click={applyMonitorsNow}>Apply start layout now</button>
          </div>

          {#if selectedBox}
            <div class="form-grid editor-fields">
              <div class="field">
                <span>Selected monitor</span>
                <strong>{selectedBox.name}</strong>
                <span class="help">
                  {selectedBox.connected ? "Connected" : "Not connected"} · status
                  {selectedBox.inLayout ? "from layout" : "uses current position"}
                </span>
              </div>
              <label class="field">
                <span>Mode</span>
                <select
                  value={selectedBox.modes.includes(selectedBox.mode) ? selectedBox.mode : ""}
                  on:change={(event) => {
                    const value = (event.currentTarget as HTMLSelectElement).value;
                    if (value) updateEditorOutput(selectedBox.name, { mode: value });
                  }}
                >
                  <option value="">Custom / current</option>
                  {#each selectedBox.modes as option}
                    <option value={option}>{option}</option>
                  {/each}
                </select>
                <input
                  value={selectedBox.mode}
                  placeholder="e.g. 1920x1080@144"
                  on:input={(event) =>
                    updateEditorOutput(selectedBox.name, {
                      mode: (event.currentTarget as HTMLInputElement).value,
                    })}
                />
                <span class="help">
                  Choose a detected resolution/FPS or type any WxH@Hz.
                </span>
              </label>
              <label class="field">
                <span>Position X</span>
                <input
                  type="number"
                  step="10"
                  value={Math.round(selectedBox.x)}
                  on:input={(event) =>
                    setSelectedPosition(
                      "x",
                      Number((event.currentTarget as HTMLInputElement).value),
                    )}
                />
              </label>
              <label class="field">
                <span>Position Y</span>
                <input
                  type="number"
                  step="10"
                  value={Math.round(selectedBox.y)}
                  on:input={(event) =>
                    setSelectedPosition(
                      "y",
                      Number((event.currentTarget as HTMLInputElement).value),
                    )}
                />
              </label>
              <label class="field">
                <span>Scale</span>
                <input
                  type="number"
                  step="0.05"
                  min="0.1"
                  value={selectedBox.scale}
                  on:input={(event) =>
                    updateEditorOutput(selectedBox.name, {
                      scale: Number((event.currentTarget as HTMLInputElement).value),
                    })}
                />
              </label>
            </div>
          {:else}
            <p class="help">Click a monitor to edit its mode, position and scale.</p>
          {/if}

          {#if editorDirty}
            <p class="help">
              Layout changes are in the editor. Save them to the profile, then apply.
            </p>
          {/if}
        </div>

        <div class="card">
          <h2>Detected monitors</h2>
          {#if monitorOptions.length}
            <ul class="list">
              {#each monitorOptions as monitor}
                <li>
                  <span>
                    <strong>{monitor.name}</strong>
                    <span class="mono small muted"> {monitor.mode}</span>
                  </span>
                  <span class="mono small">
                    {monitor.x}x{monitor.y} · scale {monitor.scale}
                    {#if monitor.disabled}<span class="badge danger">disabled</span>{/if}
                  </span>
                </li>
              {/each}
            </ul>
          {:else}
            <div class="empty">
              <strong>No monitors detected</strong>
              <span class="muted">Is Hyprland running? Check hyprctl monitors.</span>
            </div>
          {/if}
          {#if savedMonitor}
            <p class="help">
              Saved secondary monitor position:
              <span class="mono">{savedMonitor.name} y={savedMonitor.y}</span>
            </p>
          {/if}
        </div>
      </section>
    {/if}

    {#if tab === "tools"}
      <section class="grid">
        <div class="card">
          <h2>Repositories</h2>
          <p class="muted small">
            Names from <span class="mono">repositories.json</span>. Click opens the
            GitHub repository in the browser.
          </p>
          {#if Object.keys(repos).length}
            <ul class="list">
              {#each Object.entries(repos) as [name, repo]}
                <li>
                  <span class="repo-main">
                    <strong>{name}</strong>
                    <button class="link" on:click={() => openExternal(`https://github.com/${String(repo)}`)}>
                      {String(repo)} ↗
                    </button>
                  </span>
                  {#if advanced}
                    <span class="row wrap">
                      <button class="tiny" on:click={() => editRepository(name, String(repo))}>Edit</button>
                      <button class="tiny danger" disabled={busy} on:click={() => removeRepository(name)}>Delete</button>
                    </span>
                  {/if}
                </li>
              {/each}
            </ul>
          {:else}
            <div class="empty">
              <strong>No repositories</strong>
              <span class="muted">
                {advanced
                  ? "Add the first repository below."
                  : "Enable Advanced to add or edit repositories."}
              </span>
            </div>
          {/if}

          {#if advanced}
            <div class="repo-form">
              <h3>{repoEditOriginal ? "Edit repository" : "Add repository"}</h3>
              <div class="form-grid">
                <label class="field">
                  <span>Name</span>
                  <input bind:value={repoFormName} placeholder="e.g. Ninjabrain-Bot" />
                </label>
                <label class="field">
                  <span>GitHub repository</span>
                  <input bind:value={repoFormSlug} placeholder="owner/repo" />
                </label>
              </div>
              <div class="row wrap">
                <button class="primary" disabled={busy} on:click={saveRepository}>
                  {repoEditOriginal ? "Save changes" : "Add repository"}
                </button>
                {#if repoEditOriginal}
                  <button disabled={busy} on:click={resetRepoForm}>Cancel</button>
                {/if}
              </div>
              <p class="help">
                Written atomically to <span class="mono">repositories.json</span>; unknown
                top-level fields are preserved.
              </p>
            </div>
          {:else}
            <p class="help">
              Repository editing is available in <strong>Advanced</strong>. Simple mode
              only lists the configured repositories.
            </p>
          {/if}

          <div class="row wrap">
            <button disabled={busy} on:click={loadTools}>Reload</button>
          </div>
        </div>

        <div class="card">
          <h2>Installed JARs</h2>
          {#if installedJars.length}
            <ul class="list">
              {#each installedJars as jar}
                <li><span class="mono small">{jar}</span></li>
              {/each}
            </ul>
          {:else}
            <div class="empty">
              <strong>No JARs found</strong>
              <span class="muted">They appear after a tool has been started once.</span>
            </div>
          {/if}
        </div>
      </section>
    {/if}

    {#if tab === "settings"}
      <section class="grid">
        <div class="card">
          <h2>Audio splitter</h2>
          <p>
            Status:
            <strong>{audioState?.enabled ? "Enabled" : "Disabled"}</strong>
            {#if audioState?.target}<span class="mono small"> → {audioState.target}</span>{/if}
          </p>
          <div class="row wrap">
            <input bind:value={audioTarget} placeholder="Sink (empty = default)" />
            <button disabled={busy} on:click={enableAudio}>Enable</button>
            <button disabled={busy} on:click={disableAudio}>Disable</button>
          </div>
          {#if audioState?.sinks?.length}
            <p class="help">Sinks: {audioState.sinks.join(", ")}</p>
          {/if}
        </div>

        <div class="card">
          <h2>World cleanup</h2>
          <div class="switch-list">
            <Switch
              checked={worldCleanupEnabled}
              label="Delete old worlds when the session ends"
              hint="Adds or removes $HYPRMCSR delete-old-worlds in onDestroy."
              on:change={(event) => setWorldCleanup(event.detail)}
            />
          </div>
          {#if profileConfig}
            {#if worldCleanup}
              <p class="help">
                Current: <span class="mono">{worldCleanup.regex}</span> · keep
                <strong>{worldCleanup.keep}</strong> newest worlds.
              </p>
            {:else}
              <p class="help">
                Automatic cleanup is off. No delete-old-worlds command runs at session end.
              </p>
            {/if}
            {#if advanced}
              <div class="form-grid">
                <label class="field">
                  <span>World name regex</span>
                  <input bind:value={worldRegex} placeholder="^Random Speedrun " />
                </label>
                <label class="field">
                  <span>Keep newest matching worlds</span>
                  <input bind:value={worldKeep} type="number" min="0" />
                </label>
              </div>
              <div class="row wrap">
                <button disabled={busy} on:click={saveWorldCleanupSettings}>
                  Save cleanup settings
                </button>
                <button class="danger" disabled={busy} on:click={deleteWorlds}>
                  Delete old worlds now
                </button>
              </div>
              <p class="help">
                “Delete old worlds now” runs immediately and cannot be undone. The switch
                above only controls automatic cleanup at session end.
              </p>
            {:else}
              <p class="help">
                Regex and keep count are editable in <strong>Advanced</strong>.
              </p>
            {/if}
          {:else}
            <p class="muted small">Loading profile…</p>
          {/if}
        </div>

        <div class="card">
          <h2>Dependencies</h2>
          {#if depsReport}
            {#each [...(depsReport.required ?? []), ...(depsReport.optional ?? [])] as dep}
              <p class:bad={dep.required && !dep.found}>
                {dep.found ? "✓" : "✗"} {dep.name} — {dep.purpose}
                {#if !dep.found}<span class="muted small"> · {dep.install_hint}</span>{/if}
              </p>
            {/each}
          {:else}
            <p class="muted small">Loading…</p>
          {/if}
        </div>

        <div class="card">
          <h2>Version &amp; Log</h2>
          {#if versionInfo}
            <p>{versionInfo.version}</p>
            <p class="muted mono small">{versionInfo.commit ?? "no Git commit"}</p>
          {/if}
          <pre class="mono small log">{logText || "No log available."}</pre>
          <button disabled={busy} on:click={loadSettings}>Reload</button>
        </div>
      </section>
    {/if}
  </main>
</div>

{#if showWizard}
  <div class="modal-backdrop" role="presentation" on:click={(event) => { if (event.target === event.currentTarget) closeWizard(); }}>
    <div class="modal" role="dialog" aria-modal="true" aria-labelledby="wizard-title">
      <div class="card-head">
        <div>
          <span class="eyebrow">New profile</span>
          <h2 id="wizard-title">Ready in a few steps</h2>
        </div>
        <button class="banner-close" on:click={closeWizard} aria-label="Close">×</button>
      </div>

      {#if wizardError}<div class="banner error">{wizardError}</div>{/if}

      <div class="wizard-steps">
        <section>
          <h3>1 · Name</h3>
          <label class="field">
            <span>Profile name</span>
            <input bind:value={wizardName} placeholder="e.g. ranked" />
            <span class="help">Letters, numbers, dots, underscores, hyphens.</span>
          </label>
        </section>

        <section>
          <h3>2 · PrismLauncher</h3>
          <label class="field">
            <span>Instance</span>
            <input list="wizard-instances" bind:value={wizardInstance} placeholder="e.g. 1.16.1" />
            <datalist id="wizard-instances">
              {#each wizardInstances as instance}
                <option value={instance.id}>{instance.id}</option>
              {/each}
            </datalist>
            <span class="help">Detected: {wizardPrefix || "PrismLauncher not found"}</span>
          </label>
          <Switch
            bind:checked={wizardFlatpak}
            label="PrismLauncher runs as a Flatpak"
          />
        </section>

        <section>
          <h3>3 · Behavior</h3>
          <Switch
            bind:checked={wizardObserve}
            label="Observe state"
            hint="Detect Hermes or Minecraft state automatically."
          />
          <Switch
            bind:checked={wizardAutoLaunch}
            label="Start Minecraft automatically"
            hint="Starts the instance when the session starts."
          />
          <Switch
            bind:checked={wizardWrapper}
            label="Configure wrapper automatically"
            hint="Writes the hyprmcsr wrapper into PrismLauncher."
          />
        </section>
      </div>

      <p class="help">
        New profiles start without preset mode sizes. Add modes and sizes later
        in Advanced mode.
      </p>

      {#if wizardDeps && !wizardDeps.ok}
        <div class="banner error">
          Required dependencies are missing. The session will not start until they are installed.
        </div>
      {/if}

      <div class="row wrap modal-actions">
        <button class="primary" disabled={wizardBusy} on:click={createWizard}>
          {wizardBusy ? "Creating…" : "Create and select profile"}
        </button>
        <button disabled={wizardBusy} on:click={closeWizard}>Cancel</button>
      </div>
    </div>
  </div>
{/if}
