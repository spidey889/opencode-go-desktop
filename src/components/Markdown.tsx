import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { ExternalLink } from "./ExternalLink";

export function Markdown({ content }: { content: string }) {
  return (
    <div className="markdown">
      <ReactMarkdown
        remarkPlugins={[remarkGfm]}
        components={{
          a: ({ children, href }) => href
            ? <ExternalLink href={href}>{children}</ExternalLink>
            : <span>{children}</span>
        }}
      >
        {content}
      </ReactMarkdown>
    </div>
  );
}
