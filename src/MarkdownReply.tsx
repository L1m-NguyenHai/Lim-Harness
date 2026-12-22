import { t, tr } from "./i18n";
import { memo, useSyncExternalStore } from "react";
import type { ReactNode } from "react";
import { Workflow } from "lucide-react";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { browser, native } from "./core";
import { codeViewer, onCodeViewers, showCode } from "./panel-bridge";

/** A code block; when a plugin's panel shows its language, with a button that opens it there. */
function CodeBlock({ language, code, children }: { language: string; code: string; children: ReactNode }) {
  const viewer = useSyncExternalStore(onCodeViewers, () => codeViewer(language));
  if (!viewer || !code.trim()) return <pre>{children}</pre>;
  return <div className="code-with-viewer">
    <pre>{children}</pre>
    <button type="button" className="secondary-button" onClick={() => showCode(language, code)}><Workflow size={14} aria-hidden="true" /> {t("Mở trong {0}", tr(viewer))}</button>
  </div>;
}

const MarkdownReply = memo(function MarkdownReply({ text, onError }: {
  text: string;
  onError: (message: string) => void;
}) {
  return <div className="markdown-reply">
    <Markdown
      skipHtml
      disallowedElements={["img"]}
      remarkPlugins={[remarkGfm]}
      components={{
        a: ({ href, children }) => {
          if (href?.startsWith("#")) return <a href={href}>{children}</a>;
          if (!href || !/^https?:\/\//i.test(href)) return <>{children}</>;
          return <a href={href} target="_blank" rel="noopener noreferrer" onClick={native ? (event) => {
            event.preventDefault();
            void browser.open(href, true).catch((error) => onError(tr(String(error))));
          } : undefined}>{children}</a>;
        },
        pre: ({ node, children }) => {
          const block = node?.children[0];
          if (block?.type !== "element") return <pre>{children}</pre>;
          const names = block.properties.className;
          const language = Array.isArray(names) ? String(names[0] ?? "").replace("language-", "") : "";
          const text = block.children[0];
          return <CodeBlock language={language} code={text?.type === "text" ? text.value : ""}>{children}</CodeBlock>;
        },
        table: ({ children }) => <div className="markdown-table"><table>{children}</table></div>,
      }}
    >{text}</Markdown>
  </div>;
});

export default MarkdownReply;
