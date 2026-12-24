import { invoke } from "@tauri-apps/api/core";
import { Blocks } from "lucide-react";
import { useCallback } from "react";
import type { InferenceSettings } from "./core";
import { t, tr } from "./i18n";
import { ProjectChoice, type Choice } from "./ProjectChoice";

/** The skills and agents of the working folder (harness_plugins::project); `listed` is how many skills the model is told about. */
type Extras = Choice & {
  agents: { pack: { id: string; name: string; description: string }; text: string }[];
  skills: { name: string; description: string; text: string }[];
  problems: { file: string; reason: string }[];
  listed: number;
};

/** Under the composer: whether the project's agents and skills are used, and the choice. */
export function ProjectExtras({ settings, contextSize, busy, onChanged }: { settings: InferenceSettings; contextSize: number; busy: boolean; onChanged: () => void }) {
  const load = useCallback(() => invoke<Extras | null>("project_extras_state", { settings, contextSize }), [settings, contextSize]);
  const working = settings.agentMode || settings.codeMode;
  return <ProjectChoice<Extras> icon={Blocks} load={load} busy={busy} onChanged={onChanged}
    decide={(digest, allowed) => invoke("project_extras_decide", { folder: settings.agentWorkspace, digest, allowed })}
    decidable={({ agents, skills }) => agents.length + skills.length > 0}
    label={({ state, agents, skills }) => {
      // Chat reads no skills, but a project's agent can be picked from it.
      if (!working && !agents.length) return "";
      if (!agents.length && !skills.length) return t("Tệp agent hoặc skill của dự án bị lỗi — ");
      return {
        new: t("Dự án có {0} agent và {1} skill, chưa được dùng — ", agents.length, skills.length),
        changed: t("Agent hoặc skill của dự án đã thay đổi, tạm không dùng — "),
        allowed: t("Đang dùng {0} agent và {1} skill của dự án — ", agents.length, skills.length),
        refused: t("Không dùng agent và skill của dự án — "),
      }[state];
    }}
    title={t("Agent và skill của dự án")}
    description={t("Các tệp này đi kèm thư mục dự án. Hãy mở từng mục để đọc, và chỉ cho dùng nếu bạn tin người viết. Agent chỉ thu hẹp quyền của Chat, Agent hoặc Code; ghi tệp và chạy lệnh vẫn hỏi bạn như trước.")}>
    {({ agents, skills, problems, listed }) => <div className="extras-list">
      {agents.map(({ pack, text }) => <details key={`agent:${pack.id}`}>
        <summary><strong>{pack.name}</strong> · agent{pack.description && ` · ${pack.description}`}</summary>
        <pre tabIndex={0}>{text}</pre>
      </details>)}
      {skills.map(({ name, description, text }) => <details key={`skill:${name}`}>
        <summary><strong>{name}</strong> · skill · {description}</summary>
        <pre tabIndex={0}>{text}</pre>
      </details>)}
      {problems.length > 0 && <>
        <p className="dialog-description">{t("Không dùng được:")}</p>
        <ul>{problems.map(({ file, reason }) => <li key={file}><code>{file}</code> {tr(reason)}</li>)}</ul>
      </>}
      {working && listed < skills.length && <p className="dialog-description">{t("Context hiện tại chỉ đủ chỗ giới thiệu {0}/{1} skill cho model. Tăng context, bớt skill hoặc viết mô tả ngắn hơn.", listed, skills.length)}</p>}
    </div>}
  </ProjectChoice>;
}
