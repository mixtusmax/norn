import { useState } from "react";

import { useT } from "../i18n";
import { call, errorMessage, type Project, type Workspace } from "../lib/norn";
import { Button, Modal, TextField } from "./ui";

export function NewWorkspaceDialog({
  project,
  onClose,
  onCreated,
}: {
  project: Project;
  onClose: () => void;
  onCreated: (w: Workspace) => void;
}) {
  const t = useT();
  const [name, setName] = useState("");
  const [base, setBase] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const submit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!name.trim() || busy) return;
    setBusy(true);
    setError(null);
    try {
      const ws = await call("workspace.create", {
        projectId: project.id,
        name: name.trim(),
        worktree: true,
        ...(base.trim() ? { baseRef: base.trim() } : {}),
      });
      onCreated(ws);
    } catch (err) {
      setError(errorMessage(err));
      setBusy(false);
    }
  };

  return (
    <Modal title={`${t("ws.newTitle")} · ${project.name}`} onClose={onClose}>
      <form onSubmit={(e) => void submit(e)} className="flex flex-col gap-4">
        <TextField
          label={t("ws.name")}
          placeholder={t("ws.namePlaceholder")}
          hint={t("ws.nameHint")}
          value={name}
          onChange={(e) => setName(e.target.value)}
          autoFocus
          spellCheck={false}
        />
        <TextField
          label={t("ws.base")}
          placeholder={project.defaultBranch ?? "HEAD"}
          hint={t("ws.baseHint", { branch: project.defaultBranch ?? "HEAD" })}
          value={base}
          onChange={(e) => setBase(e.target.value)}
          spellCheck={false}
        />
        {error && <p className="selectable rounded-md bg-err/10 px-3 py-2 text-[12px] text-err">{error}</p>}
        <div className="flex justify-end gap-2">
          <Button onClick={onClose}>{t("ws.cancel")}</Button>
          <Button type="submit" variant="primary" disabled={!name.trim() || busy}>
            {busy ? t("ws.creating") : t("ws.create")}
          </Button>
        </div>
      </form>
    </Modal>
  );
}
