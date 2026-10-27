import { memo } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";

const components: Components = {
  a({ href, title, children }) {
    const label = typeof children === "string" ? children : Array.isArray(children) && children.length === 1 ? children[0] : null;
    const cite = typeof label === "string" && /^\d{1,3}$/.test(label);
    return (
      <a href={href} target="_blank" rel="noopener noreferrer" title={title} className={cite ? "cite" : undefined}>
        {children}
      </a>
    );
  },
};

export const Markdown = memo(function Markdown({ text }: { text: string }) {
  return (
    <div className="md">
      <ReactMarkdown remarkPlugins={[remarkGfm]} components={components}>
        {text}
      </ReactMarkdown>
    </div>
  );
});
