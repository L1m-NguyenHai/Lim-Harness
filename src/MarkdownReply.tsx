import { tr } from "./i18n";
import { memo } from "react";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { browser, native } from "./core";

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
        table: ({ children }) => <div className="markdown-table"><table>{children}</table></div>,
      }}
    >{text}</Markdown>
  </div>;
});

export default MarkdownReply;
