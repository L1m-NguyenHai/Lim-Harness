// Model answers as formatted text. Raw HTML is dropped, and images are never loaded: their
// address could carry words of the chat to someone else's server.
import { memo } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { ImageOff } from "lucide-react";
import { t } from "./i18n.ts";
import { CopyButton } from "./parts.tsx";

const isWeb = (url: string | undefined): url is string => /^https?:\/\//i.test(url ?? "");
export const WebLink = ({ href, children }: { href?: string; children?: React.ReactNode }) =>
  isWeb(href) ? <a href={href} target="_blank" rel="noopener noreferrer">{children}</a> : <>{children}</>;

export default memo(function Markdown({ text }: { text: string }) {
  return <div className="markdown">
    <ReactMarkdown skipHtml remarkPlugins={[remarkGfm]} components={{
      a: WebLink,
      img: ({ alt }) => <span className="no-image"><ImageOff aria-hidden="true" />{t("chat.image.blocked", alt || t("chat.image.unnamed"))}</span>,
      table: ({ children }) => <div className="table" tabIndex={0}><table>{children}</table></div>,
      pre: ({ node, children }) => {
        const code = node?.children[0];
        const inner = code?.type === "element" ? code.children[0] : undefined;
        return <div className="code"><pre tabIndex={0}>{children}</pre><CopyButton text={inner?.type === "text" ? inner.value : ""} /></div>;
      },
    }}>{text}</ReactMarkdown>
  </div>;
});
