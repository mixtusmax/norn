import { confirm } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useMemo, useState } from "react";

import { useLanguage, useT } from "../i18n";
import type { MessageKey } from "../i18n/en";
import { applyProfile, deleteProfile, deleteProvider, reportError } from "../lib/actions";
import {
  call,
  errorMessage,
  type ApiStyle,
  type AuthStyle,
  type BalanceQuery,
  type ConfigBackup,
  type ModelPrice,
  type Profile,
  type ProfileApplyResult,
  type ProfileEntry,
  type Provider,
  type ProviderBalanceResult,
  type ProviderLoginResult,
  type ProviderPreset,
  type ProviderTestResult,
  type UsageBreakdown,
  type UsageSummary,
} from "../lib/norn";
import { refreshUsage, useStore } from "../lib/store";
import { TerminalView } from "./TerminalView";
import { Button, Icon, Modal, TextField } from "./ui";

export type ProvidersTab = "profiles" | "providers" | "backups" | "usage";

export function formatUsd(micros: number): string {
  const usd = micros / 1_000_000;
  if (usd > 0 && usd < 0.01) return `$${usd.toFixed(4)}`;
  return `$${usd.toFixed(2)}`;
}

function formatTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(2)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}k`;
  return String(n);
}

function formatTime(ms: number): string {
  return new Date(ms).toLocaleString();
}

export function ProvidersView({ initialTab = "profiles" }: { initialTab?: ProvidersTab }) {
  const t = useT();
  const [tab, setTab] = useState<ProvidersTab>(initialTab);
  useEffect(() => setTab(initialTab), [initialTab]);

  const tabs: { id: ProvidersTab; label: MessageKey }[] = [
    { id: "profiles", label: "providers.tab.profiles" },
    { id: "providers", label: "providers.tab.providers" },
    { id: "backups", label: "providers.tab.backups" },
    { id: "usage", label: "providers.tab.usage" },
  ];

  return (
    <div className="mx-auto flex w-full max-w-4xl flex-col gap-6 px-8 py-10">
      <div>
        <h1 className="text-xl font-semibold tracking-tight">{t("providers.title")}</h1>
        <p className="mt-1 text-muted">{t("providers.subtitle")}</p>
      </div>

      <div role="tablist" className="flex gap-1 border-b border-line">
        {tabs.map((item) => {
          const active = tab === item.id;
          return (
            <button
              key={item.id}
              type="button"
              role="tab"
              aria-selected={active}
              onClick={() => setTab(item.id)}
              className={`-mb-px border-b-2 px-3 py-2 text-[13px] font-medium transition-colors ${
                active ? "border-accent text-fg" : "border-transparent text-muted hover:text-fg"
              }`}
            >
              {t(item.label)}
            </button>
          );
        })}
      </div>

      {tab === "profiles" && <ProfilesTab />}
      {tab === "providers" && <ProvidersListTab />}
      {tab === "backups" && <BackupsTab />}
      {tab === "usage" && <UsageTab />}
    </div>
  );
}

// ------------------------------------------------------------------ Profiles

function ProfilesTab() {
  const t = useT();
  const profilesMap = useStore((s) => s.profiles);
  const providersMap = useStore((s) => s.providers);
  const connected = useStore((s) => s.connection.state === "connected");
  const [editing, setEditing] = useState<Profile | "new" | null>(null);
  const [applyingId, setApplyingId] = useState<string | null>(null);
  const [banner, setBanner] = useState<{ profileName: string; result: ProfileApplyResult } | null>(null);

  const profiles = useMemo(
    () =>
      Object.values(profilesMap).sort((a, b) =>
        a.isActive === b.isActive ? a.name.localeCompare(b.name) : a.isActive ? -1 : 1,
      ),
    [profilesMap],
  );

  const handleApply = async (p: Profile) => {
    setApplyingId(p.id);
    try {
      const res = await applyProfile(p);
      if (res) setBanner({ profileName: p.name, result: res });
    } finally {
      setApplyingId(null);
    }
  };

  return (
    <div className="flex flex-col gap-4">
      <div className="flex items-center justify-between">
        <span className="text-[12px] text-muted">{t("profiles.emptyHint")}</span>
        <Button variant="primary" disabled={!connected} onClick={() => setEditing("new")}>
          {Icon.plus}
          {t("profiles.add")}
        </Button>
      </div>

      {banner && (
        <div className="rounded-lg border border-ok/30 bg-ok/10 px-4 py-3 text-[12px]">
          <div className="font-medium text-ok">
            {t("profiles.applied", { name: banner.profileName, count: banner.result.writtenFiles.length })}
          </div>
          {banner.result.writtenFiles.length > 0 && (
            <ul className="mt-1.5 space-y-0.5 font-mono text-[11px] text-muted">
              {banner.result.writtenFiles.map((f) => (
                <li key={f.path}>
                  {f.agent} → {f.path}
                </li>
              ))}
            </ul>
          )}
          {banner.result.warnings.map((w) => (
            <p key={w} className="mt-1 text-[11px] text-warn">
              {w}
            </p>
          ))}
        </div>
      )}

      {profiles.length === 0 ? (
        <div className="rounded-lg border border-dashed border-line bg-panel px-6 py-10 text-center text-muted">
          <p className="font-medium text-fg">{t("profiles.empty")}</p>
          <p className="mt-1 text-[12px]">{t("profiles.emptyHint")}</p>
        </div>
      ) : (
        <div className="divide-y divide-line rounded-lg border border-line bg-panel">
          {profiles.map((p) => (
            <div key={p.id} className="flex items-center gap-4 px-4 py-3.5">
              <div className="min-w-0 flex-1">
                <div className="flex items-center gap-2">
                  <span className="font-medium">{p.name}</span>
                  {p.isActive && (
                    <span className="rounded-full bg-ok/15 px-2 py-0.5 text-[11px] font-medium text-ok">
                      {t("profiles.active")}
                    </span>
                  )}
                </div>
                <div className="mt-1 flex flex-wrap gap-x-4 gap-y-1 text-[12px] text-muted">
                  {(["claude-code", "codex"] as const).map((agent) => {
                    const entry = p.mapping[agent];
                    if (!entry) return null;
                    const prov = providersMap[entry.providerId];
                    const label = agent === "claude-code" ? "Claude Code" : "Codex";
                    return (
                      <span key={agent} className="font-mono text-[11.5px]">
                        <span className="text-fg">{label}</span>: {prov?.name ?? "?"}
                        {entry.model ? ` · ${entry.model}` : ""}
                      </span>
                    );
                  })}
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-2">
                <Button
                  variant={p.isActive ? "ghost" : "primary"}
                  disabled={!connected || applyingId !== null}
                  onClick={() => void handleApply(p)}
                >
                  {applyingId === p.id ? t("profiles.applying") : t("profiles.apply")}
                </Button>
                <Button disabled={!connected} onClick={() => setEditing(p)}>
                  {t("profiles.edit")}
                </Button>
                <Button
                  disabled={!connected}
                  onClick={() => void deleteProfile(p, t("profiles.deleteConfirm", { name: p.name }))}
                >
                  {t("session.remove")}
                </Button>
              </div>
            </div>
          ))}
        </div>
      )}

      {editing && (
        <ProfileEditorModal
          initial={editing === "new" ? null : editing}
          providers={Object.values(providersMap)}
          onClose={() => setEditing(null)}
        />
      )}
    </div>
  );
}

function ProfileEditorModal({
  initial,
  providers,
  onClose,
}: {
  initial: Profile | null;
  providers: Provider[];
  onClose: () => void;
}) {
  const t = useT();
  const [name, setName] = useState(initial?.name ?? "");
  const [claudeProv, setClaudeProv] = useState(initial?.mapping["claude-code"]?.providerId ?? "");
  const [claudeModel, setClaudeModel] = useState(initial?.mapping["claude-code"]?.model ?? "");
  const [codexProv, setCodexProv] = useState(initial?.mapping.codex?.providerId ?? "");
  const [codexModel, setCodexModel] = useState(initial?.mapping.codex?.model ?? "");
  const [saving, setSaving] = useState(false);

  const claudeProviders = useMemo(() => providers.filter((p) => p.apiStyle === "anthropic"), [providers]);
  const codexProviders = useMemo(
    () => providers.filter((p) => p.apiStyle === "openai-responses" || p.apiStyle === "openai-chat"),
    [providers],
  );

  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    const mapping: Record<string, ProfileEntry> = {};
    if (claudeProv) {
      mapping["claude-code"] = {
        providerId: claudeProv,
        ...(claudeModel.trim() ? { model: claudeModel.trim() } : {}),
      };
    }
    if (codexProv) {
      mapping.codex = {
        providerId: codexProv,
        ...(codexModel.trim() ? { model: codexModel.trim() } : {}),
      };
    }
    setSaving(true);
    try {
      await call("profile.save", {
        ...(initial ? { id: initial.id } : {}),
        name: name.trim(),
        mapping,
      });
      onClose();
    } catch (err) {
      await reportError(err);
    } finally {
      setSaving(false);
    }
  };

  const selectedClaude = claudeProviders.find((p) => p.id === claudeProv);
  const selectedCodex = codexProviders.find((p) => p.id === codexProv);

  return (
    <Modal title={initial ? t("profiles.edit") : t("profiles.add")} onClose={onClose}>
      <form onSubmit={(e) => void save(e)} className="flex flex-col gap-4">
        <TextField
          label={t("profiles.name")}
          placeholder={t("profiles.namePlaceholder")}
          value={name}
          onChange={(e) => setName(e.target.value)}
          required
        />

        <AgentMappingField
          label="Claude Code"
          providers={claudeProviders}
          providerId={claudeProv}
          onProviderChange={(id) => {
            setClaudeProv(id);
            const p = claudeProviders.find((x) => x.id === id);
            setClaudeModel(p?.defaultModel ?? p?.models[0] ?? "");
          }}
          model={claudeModel}
          onModelChange={setClaudeModel}
          suggestedModels={selectedClaude?.models ?? []}
        />

        <AgentMappingField
          label="Codex"
          providers={codexProviders}
          providerId={codexProv}
          onProviderChange={(id) => {
            setCodexProv(id);
            const p = codexProviders.find((x) => x.id === id);
            setCodexModel(p?.defaultModel ?? p?.models[0] ?? "");
          }}
          model={codexModel}
          onModelChange={setCodexModel}
          suggestedModels={selectedCodex?.models ?? []}
        />

        <div className="flex justify-end gap-2 pt-2">
          <Button onClick={onClose}>{t("ws.cancel")}</Button>
          <Button variant="primary" type="submit" disabled={saving || !name.trim()}>
            {saving ? t("providers.saving") : t("providers.save")}
          </Button>
        </div>
      </form>
    </Modal>
  );
}

function AgentMappingField({
  label,
  providers,
  providerId,
  onProviderChange,
  model,
  onModelChange,
  suggestedModels,
}: {
  label: string;
  providers: Provider[];
  providerId: string;
  onProviderChange: (id: string) => void;
  model: string;
  onModelChange: (m: string) => void;
  suggestedModels: string[];
}) {
  const t = useT();
  const listId = `models-${label.toLowerCase().replace(/\s+/g, "-")}`;
  return (
    <div className="rounded-md border border-line bg-bg/60 p-3">
      <div className="mb-2 text-[12px] font-medium">{label}</div>
      {providers.length === 0 ? (
        <p className="text-[11.5px] text-muted">{t("profiles.noCompatible")}</p>
      ) : (
        <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
          <select
            value={providerId}
            onChange={(e) => onProviderChange(e.target.value)}
            className="h-8 rounded-md border border-line bg-panel px-2 text-[12.5px] outline-none focus:border-accent"
          >
            <option value="">{t("profiles.unmapped")}</option>
            {providers.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
          <input
            list={listId}
            disabled={!providerId}
            value={model}
            onChange={(e) => onModelChange(e.target.value)}
            placeholder={t("profiles.modelPlaceholder")}
            className="selectable h-8 rounded-md border border-line bg-panel px-2.5 font-mono text-[12px] outline-none focus:border-accent disabled:opacity-50"
          />
          <datalist id={listId}>
            {suggestedModels.map((m) => (
              <option key={m} value={m} />
            ))}
          </datalist>
        </div>
      )}
    </div>
  );
}

// ----------------------------------------------------------------- Providers

function ProvidersListTab() {
  const t = useT();
  const providersMap = useStore((s) => s.providers);
  const presets = useStore((s) => s.presets);
  const connected = useStore((s) => s.connection.state === "connected");
  const [editing, setEditing] = useState<Provider | "new" | null>(null);
  const [loginSession, setLoginSession] = useState<{ provider: Provider; login: ProviderLoginResult } | null>(null);
  const [tests, setTests] = useState<Record<string, ProviderTestResult | "loading">>({});
  const [balances, setBalances] = useState<Record<string, ProviderBalanceResult | "loading">>({});

  const providers = useMemo(
    () => Object.values(providersMap).sort((a, b) => a.name.localeCompare(b.name)),
    [providersMap],
  );

  const runTest = async (p: Provider) => {
    setTests((prev) => ({ ...prev, [p.id]: "loading" }));
    try {
      const res = await call("provider.test", { id: p.id });
      setTests((prev) => ({ ...prev, [p.id]: res }));
    } catch (err) {
      setTests((prev) => ({
        ...prev,
        [p.id]: { ok: false, latencyMs: 0, httpStatus: null, model: "", message: errorMessage(err) },
      }));
    }
  };

  const runBalance = async (p: Provider) => {
    setBalances((prev) => ({ ...prev, [p.id]: "loading" }));
    try {
      const res = await call("provider.balance", { id: p.id });
      setBalances((prev) => ({ ...prev, [p.id]: res }));
    } catch (err) {
      setBalances((prev) => ({
        ...prev,
        [p.id]: { ok: false, rawValue: null, formatted: null, unit: null, message: errorMessage(err), checkedAtMs: Date.now() },
      }));
    }
  };

  const startLogin = async (p: Provider) => {
    try {
      const login = await call("provider.login", { id: p.id, cols: 90, rows: 22 });
      setLoginSession({ provider: p, login });
    } catch (err) {
      await reportError(err);
    }
  };

  const importLogin = async (p: Provider) => {
    try {
      await call("provider.importAccount", { id: p.id });
    } catch (err) {
      await reportError(err);
    }
  };

  const logoutAccount = async (p: Provider) => {
    if (!(await confirm(t("providers.logoutConfirm", { name: p.name }), { title: "Norn", kind: "warning" }))) return;
    try {
      await call("provider.logout", { id: p.id });
    } catch (err) {
      await reportError(err);
    }
  };

  return (
    <div className="flex flex-col gap-4">
      <div className="flex items-center justify-between">
        <span className="text-[12px] text-muted">{t("providers.apiKeyHint")}</span>
        <Button variant="primary" disabled={!connected} onClick={() => setEditing("new")}>
          {Icon.plus}
          {t("providers.add")}
        </Button>
      </div>

      {providers.length === 0 ? (
        <div className="rounded-lg border border-dashed border-line bg-panel px-6 py-10 text-center text-muted">
          <p className="font-medium text-fg">{t("providers.empty")}</p>
          <p className="mt-1 text-[12px]">{t("providers.emptyHint")}</p>
        </div>
      ) : (
        <div className="divide-y divide-line rounded-lg border border-line bg-panel">
          {providers.map((p) => {
            const test = tests[p.id];
            const bal = balances[p.id];
            const isOauth = p.authStyle === "official-oauth";
            return (
              <div key={p.id} className="flex flex-col gap-2 px-4 py-3.5">
                <div className="flex items-center gap-3">
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="font-medium">{p.name}</span>
                      <span className="rounded bg-raised px-1.5 py-0.5 font-mono text-[10.5px] text-muted">
                        {p.apiStyle}
                      </span>
                      {isOauth ? (
                        <span
                          className={`rounded px-1.5 py-0.5 text-[10.5px] font-medium ${
                            p.accountLoggedIn ? "bg-ok/15 text-ok" : "bg-warn/15 text-warn"
                          }`}
                        >
                          {p.accountLoggedIn
                            ? `${t("providers.oauthSignedIn")}${p.accountLabel ? ` · ${p.accountLabel}` : ""}`
                            : t("providers.oauthNotSignedIn")}
                        </span>
                      ) : (
                        <span
                          className={`rounded px-1.5 py-0.5 font-mono text-[10.5px] ${
                            p.hasKey ? "bg-ok/10 text-ok" : "bg-raised text-muted"
                          }`}
                        >
                          {p.keyHint ?? (p.hasKey ? t("providers.keySet") : t("providers.noKey"))}
                        </span>
                      )}
                    </div>
                    <div className="mt-0.5 truncate font-mono text-[11.5px] text-muted">
                      {isOauth ? (p.accountDir ?? "(isolated account)") : p.baseUrl || "(official default)"}
                      {p.defaultModel ? ` · ${p.defaultModel}` : ""}
                    </div>
                  </div>
                  <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                    {isOauth && (
                      <>
                        <Button variant={p.accountLoggedIn ? "ghost" : "primary"} disabled={!connected} onClick={() => void startLogin(p)}>
                          {p.accountLoggedIn ? t("providers.relogin") : t("providers.login")}
                        </Button>
                        {!p.accountLoggedIn && (
                          <Button disabled={!connected} onClick={() => void importLogin(p)}>
                            {t("providers.importLogin")}
                          </Button>
                        )}
                        {p.accountLoggedIn && (
                          <Button disabled={!connected} onClick={() => void logoutAccount(p)}>
                            {t("providers.logout")}
                          </Button>
                        )}
                      </>
                    )}
                    <Button disabled={!connected || test === "loading"} onClick={() => void runTest(p)}>
                      {test === "loading" ? t("providers.testing") : t("providers.test")}
                    </Button>
                    {!isOauth && p.balanceQuery && (
                      <Button disabled={!connected || bal === "loading"} onClick={() => void runBalance(p)}>
                        {bal === "loading" ? "…" : t("providers.balance")}
                      </Button>
                    )}
                    <Button disabled={!connected} onClick={() => setEditing(p)}>
                      {t("profiles.edit")}
                    </Button>
                    <Button
                      disabled={!connected}
                      onClick={() => void deleteProvider(p, t("providers.deleteConfirm", { name: p.name }))}
                    >
                      {t("session.remove")}
                    </Button>
                  </div>
                </div>
                {((test && test !== "loading") || (bal && bal !== "loading")) && (
                  <div className="flex flex-wrap gap-3 text-[11.5px]">
                    {test && test !== "loading" && (
                      <span className={test.ok ? "text-ok" : "text-err"}>
                        {test.ok ? "✓ " : "✗ "}
                        {test.model ? `[${test.model}] ` : ""}
                        {test.message}
                      </span>
                    )}
                    {bal && bal !== "loading" && (
                      <span className={bal.ok ? "text-accent" : "text-err"}>
                        {t("providers.balance")}: {bal.ok ? (bal.formatted ?? bal.message) : bal.message}
                      </span>
                    )}
                  </div>
                )}
              </div>
            );
          })}
        </div>
      )}

      {editing && (
        <ProviderEditorModal
          initial={editing === "new" ? null : editing}
          presets={presets}
          onClose={() => setEditing(null)}
        />
      )}

      {loginSession && (
        <AccountLoginModal
          provider={loginSession.provider}
          login={loginSession.login}
          onClose={() => {
            const p = loginSession.provider;
            setLoginSession(null);
            void runTest(p);
          }}
        />
      )}
    </div>
  );
}

function AccountLoginModal({
  provider,
  login,
  onClose,
}: {
  provider: Provider;
  login: ProviderLoginResult;
  onClose: () => void;
}) {
  const t = useT();
  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 p-6"
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <div className="flex h-[70vh] w-full max-w-3xl flex-col overflow-hidden rounded-lg border border-line bg-panel shadow-xl">
        <div className="flex items-center justify-between border-b border-line px-4 py-3">
          <div>
            <div className="font-medium">{t("providers.loginModalTitle", { name: provider.name })}</div>
            <div className="mt-0.5 text-[11.5px] text-muted">
              {t("providers.loginModalHint", { dir: login.accountDir })}
            </div>
          </div>
          <Button variant="primary" onClick={onClose}>
            {t("providers.done")}
          </Button>
        </div>
        <div className="min-h-0 flex-1 bg-[var(--term-bg)]">
          <TerminalView terminalId={login.terminalId} focused />
        </div>
      </div>
    </div>
  );
}

function ProviderEditorModal({
  initial,
  presets,
  onClose,
}: {
  initial: Provider | null;
  presets: ProviderPreset[];
  onClose: () => void;
}) {
  const t = useT();
  const lang = useLanguage();
  const [presetId, setPresetId] = useState<string | null>(initial?.presetId ?? null);
  const [name, setName] = useState(initial?.name ?? "");
  const [apiStyle, setApiStyle] = useState<ApiStyle>(initial?.apiStyle ?? "anthropic");
  const [authStyle, setAuthStyle] = useState<AuthStyle>(initial?.authStyle ?? "anthropic-auth-token");
  const [baseUrl, setBaseUrl] = useState(initial?.baseUrl ?? "");
  const [apiKey, setApiKey] = useState("");
  const [clearKey, setClearKey] = useState(false);
  const [modelsText, setModelsText] = useState(initial?.models.join(", ") ?? "");
  const [defaultModel, setDefaultModel] = useState(initial?.defaultModel ?? "");
  const [showBalance, setShowBalance] = useState(!!initial?.balanceQuery);
  const [balUrl, setBalUrl] = useState(initial?.balanceQuery?.url ?? "");
  const [balPath, setBalPath] = useState(initial?.balanceQuery?.jsonPath ?? "data.total_available");
  const [balUnit, setBalUnit] = useState(initial?.balanceQuery?.unit ?? "USD");
  const [balDivisor, setBalDivisor] = useState(initial?.balanceQuery?.divisor ? String(initial.balanceQuery.divisor) : "");
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<ProviderTestResult | null>(null);
  const [saving, setSaving] = useState(false);

  const applyPreset = (pr: ProviderPreset) => {
    setPresetId(pr.id);
    if (!initial) setName(lang === "zh" ? pr.nameZh : pr.name);
    setApiStyle(pr.apiStyle);
    setAuthStyle(pr.authStyle);
    setBaseUrl(pr.baseUrl);
    setModelsText(pr.models.join(", "));
    setDefaultModel(pr.models[0] ?? "");
    setTestResult(null);
  };

  const parsedModels = () =>
    modelsText
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);

  const testDraft = async () => {
    setTesting(true);
    setTestResult(null);
    try {
      const res = await call("provider.test", {
        ...(initial ? { id: initial.id } : {}),
        apiStyle,
        authStyle,
        baseUrl: baseUrl.trim(),
        ...(apiKey.trim() ? { apiKey: apiKey.trim() } : {}),
        ...(defaultModel.trim() ? { model: defaultModel.trim() } : {}),
      });
      setTestResult(res);
    } catch (err) {
      setTestResult({ ok: false, latencyMs: 0, httpStatus: null, model: "", message: errorMessage(err) });
    } finally {
      setTesting(false);
    }
  };

  const save = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      let balanceQuery: BalanceQuery | undefined;
      if (showBalance && balUrl.trim() && balPath.trim()) {
        const div = Number(balDivisor);
        balanceQuery = {
          url: balUrl.trim(),
          jsonPath: balPath.trim(),
          ...(balUnit.trim() ? { unit: balUnit.trim() } : {}),
          ...(balDivisor.trim() && Number.isFinite(div) && div > 0 ? { divisor: div } : {}),
        };
      }
      await call("provider.save", {
        ...(initial ? { id: initial.id } : {}),
        name: name.trim(),
        ...(presetId ? { presetId } : {}),
        apiStyle,
        authStyle,
        baseUrl: baseUrl.trim(),
        ...(apiKey.trim() ? { apiKey: apiKey.trim() } : {}),
        clearKey,
        models: parsedModels(),
        ...(defaultModel.trim() ? { defaultModel: defaultModel.trim() } : {}),
        ...(balanceQuery ? { balanceQuery } : {}),
      });
      onClose();
    } catch (err) {
      await reportError(err);
    } finally {
      setSaving(false);
    }
  };

  return (
    <Modal title={initial ? t("providers.edit") : t("providers.add")} onClose={onClose}>
      <form onSubmit={(e) => void save(e)} className="flex max-h-[72vh] flex-col gap-3.5 overflow-y-auto pr-1">
        {!initial && presets.length > 0 && (
          <div>
            <div className="mb-1.5 text-[12px] font-medium">{t("providers.preset")}</div>
            <div className="flex flex-wrap gap-1.5">
              {presets.map((pr) => (
                <button
                  key={pr.id}
                  type="button"
                  onClick={() => applyPreset(pr)}
                  className={`rounded-md border px-2 py-1 text-[11.5px] transition-colors ${
                    presetId === pr.id
                      ? "border-accent bg-accent/15 text-fg"
                      : "border-line bg-bg text-muted hover:text-fg"
                  }`}
                >
                  {lang === "zh" ? pr.nameZh : pr.name}
                </button>
              ))}
            </div>
          </div>
        )}

        <TextField
          label={t("providers.name")}
          placeholder={t("providers.namePlaceholder")}
          value={name}
          onChange={(e) => setName(e.target.value)}
          required
        />

        <div className="grid grid-cols-2 gap-3">
          <label className="flex flex-col gap-1.5">
            <span className="text-[12px] font-medium">{t("providers.apiStyle")}</span>
            <select
              value={apiStyle}
              onChange={(e) => setApiStyle(e.target.value as ApiStyle)}
              className="h-8 rounded-md border border-line bg-bg px-2 text-[12.5px] outline-none focus:border-accent"
            >
              <option value="anthropic">anthropic</option>
              <option value="openai-responses">openai-responses</option>
              <option value="openai-chat">openai-chat</option>
              <option value="gemini">gemini</option>
            </select>
          </label>
          <label className="flex flex-col gap-1.5">
            <span className="text-[12px] font-medium">{t("providers.authStyle")}</span>
            <select
              value={authStyle}
              onChange={(e) => setAuthStyle(e.target.value as AuthStyle)}
              className="h-8 rounded-md border border-line bg-bg px-2 text-[12.5px] outline-none focus:border-accent"
            >
              <option value="official-oauth">Official Account (OAuth)</option>
              <option value="anthropic-auth-token">ANTHROPIC_AUTH_TOKEN (Bearer)</option>
              <option value="anthropic-api-key">ANTHROPIC_API_KEY (x-api-key)</option>
              <option value="bearer">Bearer (OpenAI / Codex)</option>
              <option value="gemini-api-key">x-goog-api-key</option>
            </select>
          </label>
        </div>

        {authStyle === "official-oauth" ? (
          <div className="rounded-md border border-accent/30 bg-accent/10 px-3 py-2.5 text-[12px] text-fg">
            {t("providers.oauthHint")}
          </div>
        ) : (
          <>
            <TextField
              label={t("providers.baseUrl")}
              placeholder={t("providers.baseUrlPlaceholder")}
              value={baseUrl}
              onChange={(e) => setBaseUrl(e.target.value)}
            />

            <TextField
              label={t("providers.apiKey")}
              type="password"
              autoComplete="off"
              placeholder={initial?.hasKey ? t("providers.apiKeyKeep") : "sk-..."}
              hint={t("providers.apiKeyHint")}
              value={apiKey}
              onChange={(e) => {
                setApiKey(e.target.value);
                if (e.target.value) setClearKey(false);
              }}
            />
            {initial?.hasKey && (
              <label className="flex items-center gap-2 text-[12px] text-muted">
                <input type="checkbox" checked={clearKey} onChange={(e) => setClearKey(e.target.checked)} />
                {t("providers.clearKey")} ({initial.keyHint})
              </label>
            )}
          </>
        )}

        <TextField
          label={t("providers.models")}
          hint={t("providers.modelsHint")}
          value={modelsText}
          onChange={(e) => setModelsText(e.target.value)}
        />
        <TextField
          label={t("providers.defaultModel")}
          value={defaultModel}
          onChange={(e) => setDefaultModel(e.target.value)}
        />

        {authStyle !== "official-oauth" && (
          <div className="rounded-md border border-line bg-bg/50 p-2.5">
            <button
              type="button"
              onClick={() => setShowBalance(!showBalance)}
              className="flex w-full items-center gap-1.5 text-left text-[12px] font-medium text-muted hover:text-fg"
            >
              <span className={`transition-transform ${showBalance ? "rotate-90" : ""}`}>{Icon.chevron}</span>
              {t("providers.balanceSection")}
            </button>
            {showBalance && (
              <div className="mt-3 flex flex-col gap-2.5">
                <TextField
                  label={t("providers.balanceUrl")}
                  placeholder="https://relay.example/v1/dashboard/billing/subscription"
                  value={balUrl}
                  onChange={(e) => setBalUrl(e.target.value)}
                />
                <div className="grid grid-cols-3 gap-2">
                  <TextField label={t("providers.balancePath")} value={balPath} onChange={(e) => setBalPath(e.target.value)} />
                  <TextField label={t("providers.balanceUnit")} value={balUnit} onChange={(e) => setBalUnit(e.target.value)} />
                  <TextField
                    label={t("providers.balanceDivisor")}
                    placeholder="1"
                    value={balDivisor}
                    onChange={(e) => setBalDivisor(e.target.value)}
                  />
                </div>
              </div>
            )}
          </div>
        )}

        {testResult && (
          <div
            className={`rounded-md border px-3 py-2 text-[12px] ${
              testResult.ok ? "border-ok/30 bg-ok/10 text-ok" : "border-err/30 bg-err/10 text-err"
            }`}
          >
            {testResult.ok ? "✓ " : "✗ "}
            {testResult.message}
          </div>
        )}

        <div className="flex items-center gap-2 pt-2">
          {authStyle !== "official-oauth" && (
            <Button disabled={testing} onClick={() => void testDraft()}>
              {testing ? t("providers.testing") : t("providers.test")}
            </Button>
          )}
          <div className="ml-auto flex gap-2">
            <Button onClick={onClose}>{t("ws.cancel")}</Button>
            <Button variant="primary" type="submit" disabled={saving || !name.trim()}>
              {saving ? t("providers.saving") : t("providers.save")}
            </Button>
          </div>
        </div>
      </form>
    </Modal>
  );
}

// ------------------------------------------------------------------- Backups

function BackupsTab() {
  const t = useT();
  const connected = useStore((s) => s.connection.state === "connected");
  const [backups, setBackups] = useState<ConfigBackup[]>([]);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const load = useCallback(async () => {
    if (!connected) return;
    try {
      setBackups(await call("backup.list", { includeContent: true }));
    } catch (err) {
      await reportError(err);
    }
  }, [connected]);

  useEffect(() => {
    void load();
  }, [load]);

  const restore = async (b: ConfigBackup) => {
    if (!(await confirm(t("backups.restoreConfirm", { path: b.targetPath }), { title: "Norn", kind: "warning" }))) {
      return;
    }
    try {
      const res = await call("backup.restore", { id: b.id });
      setNotice(t("backups.restored", { path: res.restoredPath }));
      await load();
    } catch (err) {
      await reportError(err);
    }
  };

  return (
    <div className="flex flex-col gap-4">
      <p className="text-[12px] text-muted">{t("backups.emptyHint")}</p>
      {notice && <div className="rounded-lg border border-ok/30 bg-ok/10 px-4 py-2.5 text-[12px] text-ok">{notice}</div>}
      {backups.length === 0 ? (
        <div className="rounded-lg border border-dashed border-line bg-panel px-6 py-10 text-center text-muted">
          <p className="font-medium text-fg">{t("backups.empty")}</p>
        </div>
      ) : (
        <div className="divide-y divide-line rounded-lg border border-line bg-panel">
          {backups.map((b) => {
            const isOpen = expanded === b.id;
            return (
              <div key={b.id} className="px-4 py-3">
                <div className="flex items-center gap-3">
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2">
                      <span className="rounded bg-raised px-1.5 py-0.5 font-mono text-[10.5px] text-muted">{b.agent}</span>
                      <span className="truncate font-medium">{b.reason}</span>
                      <span className="text-[11px] text-muted">{formatTime(b.createdAtMs)}</span>
                    </div>
                    <div className="mt-0.5 truncate font-mono text-[11.5px] text-muted">
                      {b.targetPath} · {b.existed ? `${b.sizeBytes} B` : t("backups.newFile")}
                    </div>
                  </div>
                  <div className="flex shrink-0 gap-1.5">
                    {b.existed && (
                      <Button onClick={() => setExpanded(isOpen ? null : b.id)}>
                        {isOpen ? t("backups.hide") : t("backups.preview")}
                      </Button>
                    )}
                    <Button variant="primary" disabled={!connected} onClick={() => void restore(b)}>
                      {t("backups.restore")}
                    </Button>
                  </div>
                </div>
                {isOpen && b.content !== undefined && (
                  <pre className="selectable mt-3 max-h-64 overflow-auto rounded-md border border-line bg-bg p-3 font-mono text-[11.5px] text-fg">
                    {b.content}
                  </pre>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

// --------------------------------------------------------------------- Usage

function UsageTab() {
  const t = useT();
  const connected = useStore((s) => s.connection.state === "connected");
  const storeUsage = useStore((s) => s.usage);
  const [days, setDays] = useState<number>(7);
  const [summary, setSummary] = useState<UsageSummary | null>(storeUsage);
  const [scanning, setScanning] = useState(false);
  const [showPricing, setShowPricing] = useState(false);
  const [prices, setPrices] = useState<ModelPrice[]>([]);
  const [pricingSaved, setPricingSaved] = useState(false);

  const loadSummary = useCallback(
    async (d: number) => {
      if (!connected) return;
      try {
        setSummary(await call("usage.summary", { days: d }));
      } catch (err) {
        await reportError(err);
      }
    },
    [connected],
  );

  useEffect(() => {
    void loadSummary(days);
  }, [days, loadSummary, storeUsage?.lastScannedMs]);

  useEffect(() => {
    if (!showPricing || !connected) return;
    void call("pricing.list", {}).then(setPrices).catch(reportError);
  }, [showPricing, connected]);

  const handleRefresh = async () => {
    setScanning(true);
    try {
      const updated = await refreshUsage(days);
      setSummary(updated);
    } catch (err) {
      await reportError(err);
    } finally {
      setScanning(false);
    }
  };

  const savePricing = async () => {
    setPricingSaved(false);
    try {
      const saved = await call("pricing.save", { prices: prices.filter((p) => p.model.trim()) });
      setPrices(saved);
      setPricingSaved(true);
      await loadSummary(days);
    } catch (err) {
      await reportError(err);
    }
  };

  const s = summary ?? storeUsage;

  return (
    <div className="flex flex-col gap-5">
      <div className="flex flex-wrap items-center gap-3">
        <div className="inline-flex rounded-md border border-line bg-raised p-0.5">
          {[7, 30].map((d) => (
            <button
              key={d}
              type="button"
              onClick={() => setDays(d)}
              className={`h-7 rounded px-3 text-[12px] transition-colors ${
                days === d ? "bg-panel text-fg shadow-sm" : "text-muted hover:text-fg"
              }`}
            >
              {t("usage.period", { days: d })}
            </button>
          ))}
        </div>
        <Button className="ml-auto" disabled={!connected || scanning} onClick={() => void handleRefresh()}>
          {scanning ? t("usage.refreshing") : t("usage.refresh")}
        </Button>
      </div>

      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div className="rounded-lg border border-line bg-panel px-4 py-3.5">
          <div className="text-[11.5px] text-muted">{t("usage.today")}</div>
          <div className="mt-1 font-mono text-2xl font-semibold">{formatUsd(s?.todayCostMicros ?? 0)}</div>
          <div className="mt-0.5 text-[12px] text-muted">
            {t("usage.tokens", { n: formatTokens(s?.todayTokens ?? 0) })}
          </div>
        </div>
        <div className="rounded-lg border border-line bg-panel px-4 py-3.5">
          <div className="text-[11.5px] text-muted">{t("usage.period", { days: s?.periodDays ?? days })}</div>
          <div className="mt-1 font-mono text-2xl font-semibold">{formatUsd(s?.periodCostMicros ?? 0)}</div>
          <div className="mt-0.5 text-[12px] text-muted">
            {t("usage.tokens", { n: formatTokens(s?.periodTokens ?? 0) })}
          </div>
        </div>
      </div>

      {s && s.unpricedModels.length > 0 && (
        <div className="rounded-lg border border-warn/30 bg-warn/10 px-4 py-2.5 text-[12px] text-warn">
          {t("usage.unpriced", { models: s.unpricedModels.join(", ") })}
        </div>
      )}

      {!s || (s.byAgent.length === 0 && s.byModel.length === 0) ? (
        <div className="rounded-lg border border-dashed border-line bg-panel px-6 py-8 text-center text-muted">
          {t("usage.empty")}
        </div>
      ) : (
        <>
          <UsageTable title={t("usage.byAgent")} rows={s.byAgent} />
          <UsageTable title={t("usage.byModel")} rows={s.byModel} />
        </>
      )}

      <div className="rounded-lg border border-line bg-panel p-4">
        <button
          type="button"
          onClick={() => setShowPricing(!showPricing)}
          className="flex w-full items-center gap-1.5 text-left text-[13px] font-medium"
        >
          <span className={`text-muted transition-transform ${showPricing ? "rotate-90" : ""}`}>{Icon.chevron}</span>
          {t("usage.pricingTitle")}
        </button>
        {showPricing && (
          <div className="mt-3 flex flex-col gap-3">
            <div className="overflow-x-auto">
              <table className="w-full text-left text-[12px]">
                <thead className="border-b border-line text-muted">
                  <tr>
                    <th className="py-1.5 pr-2">Model prefix</th>
                    <th className="py-1.5 pr-2">Input</th>
                    <th className="py-1.5 pr-2">Output</th>
                    <th className="py-1.5 pr-2">Cache R</th>
                    <th className="py-1.5 pr-2">Cache W</th>
                    <th className="py-1.5" />
                  </tr>
                </thead>
                <tbody className="divide-y divide-line">
                  {prices.map((row, idx) => (
                    <tr key={idx}>
                      <td className="py-1.5 pr-2">
                        <input
                          value={row.model}
                          onChange={(e) =>
                            setPrices((prev) => prev.map((r, i) => (i === idx ? { ...r, model: e.target.value } : r)))
                          }
                          className="selectable h-7 w-44 rounded border border-line bg-bg px-2 font-mono text-[11.5px]"
                        />
                      </td>
                      {(["inputPerMillion", "outputPerMillion", "cacheReadPerMillion", "cacheWritePerMillion"] as const).map(
                        (field) => (
                          <td key={field} className="py-1.5 pr-2">
                            <input
                              type="number"
                              step="0.01"
                              min="0"
                              value={row[field]}
                              onChange={(e) => {
                                const v = Number(e.target.value);
                                setPrices((prev) =>
                                  prev.map((r, i) => (i === idx ? { ...r, [field]: Number.isFinite(v) ? v : 0 } : r)),
                                );
                              }}
                              className="selectable h-7 w-20 rounded border border-line bg-bg px-2 font-mono text-[11.5px]"
                            />
                          </td>
                        ),
                      )}
                      <td className="py-1.5 text-right">
                        <button
                          type="button"
                          onClick={() => setPrices((prev) => prev.filter((_, i) => i !== idx))}
                          className="text-muted hover:text-err"
                          aria-label="remove"
                        >
                          {Icon.close}
                        </button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <div className="flex items-center gap-2">
              <Button
                onClick={() =>
                  setPrices((prev) => [
                    ...prev,
                    { model: "", inputPerMillion: 0, outputPerMillion: 0, cacheReadPerMillion: 0, cacheWritePerMillion: 0 },
                  ])
                }
              >
                {Icon.plus}
                {t("usage.pricingAdd")}
              </Button>
              {pricingSaved && <span className="text-[12px] text-ok">{t("usage.pricingSaved")}</span>}
              <Button variant="primary" className="ml-auto" onClick={() => void savePricing()}>
                {t("usage.pricingSave")}
              </Button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

function UsageTable({ title, rows }: { title: string; rows: UsageBreakdown[] }) {
  const t = useT();
  return (
    <section>
      <h2 className="mb-2 text-[11px] font-medium text-muted">{title}</h2>
      <div className="overflow-x-auto rounded-lg border border-line bg-panel">
        <table className="w-full text-left text-[12px]">
          <thead className="border-b border-line text-[11px] text-muted">
            <tr>
              <th className="px-4 py-2 font-medium">{t("usage.col.name")}</th>
              <th className="px-3 py-2 text-right font-medium">{t("usage.col.requests")}</th>
              <th className="px-3 py-2 text-right font-medium">{t("usage.col.input")}</th>
              <th className="px-3 py-2 text-right font-medium">{t("usage.col.output")}</th>
              <th className="px-3 py-2 text-right font-medium">{t("usage.col.cache")}</th>
              <th className="px-4 py-2 text-right font-medium">{t("usage.col.cost")}</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-line">
            {rows.map((r) => (
              <tr key={r.key}>
                <td className="px-4 py-2 font-mono">{r.key}</td>
                <td className="px-3 py-2 text-right font-mono text-muted">{r.requests}</td>
                <td className="px-3 py-2 text-right font-mono text-muted">{formatTokens(r.inputTokens)}</td>
                <td className="px-3 py-2 text-right font-mono text-muted">{formatTokens(r.outputTokens)}</td>
                <td className="px-3 py-2 text-right font-mono text-muted">
                  {formatTokens(r.cacheReadTokens)} / {formatTokens(r.cacheWriteTokens)}
                </td>
                <td className="px-4 py-2 text-right font-mono font-medium">{formatUsd(r.costMicros)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}
