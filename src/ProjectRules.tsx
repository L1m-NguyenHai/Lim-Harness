import { invoke } from "@tauri-apps/api/core";
import { ScrollText } from "lucide-react";
import { useCallback } from "react";
import type { InferenceSettings } from "./core";
import { t } from "./i18n";
import { ProjectChoice, type Choice } from "./ProjectChoice";

/** The AGENTS.md of the working folder (harness_core::rules); `used` is the percentage that fits. */
type Rules = Choice & { used: number; text: string };

/** Under the composer in Agent and Code: whether the project's AGENTS.md is used, and the choice. */
export function ProjectRules({ settings, contextSize, busy, onChanged }: { settings: InferenceSettings; contextSize: number; busy: boolean; onChanged: () => void }) {
  const load = useCallback(() => invoke<Rules | null>("project_rules_state", { settings, contextSize }), [settings, contextSize]);
  return <ProjectChoice<Rules> icon={ScrollText} load={load} busy={busy} onChanged={onChanged}
    decide={(digest, allowed) => invoke("project_rules_decide", { folder: settings.agentWorkspace, digest, allowed })}
    label={({ state }) => ({
      new: t("Dự án có AGENTS.md, chưa được dùng — "),
      changed: t("AGENTS.md đã thay đổi, tạm không dùng — "),
      allowed: t("Đang theo AGENTS.md — "),
      refused: t("Không dùng AGENTS.md — "),
    }[state])}
    title={t("Quy tắc của dự án")}
    description={t("Agent và Code sẽ làm theo nội dung này khi làm việc trong thư mục. Chỉ cho dùng nếu bạn tin người viết. Ghi tệp và chạy lệnh vẫn hỏi bạn như trước.")}>
    {(rules) => <>
      <pre tabIndex={0}>{rules.text}</pre>
      {rules.used < 100 && <p className="dialog-description">{rules.used > 0
        ? t("Context hiện tại chỉ đủ cho khoảng {0}% đầu. Tăng context để dùng cả tệp.", rules.used)
        : t("Context hiện tại không đủ chỗ cho tệp này. Tăng context để dùng.")}</p>}
    </>}
  </ProjectChoice>;
}
