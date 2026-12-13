import { lazy, memo, Suspense, useRef, type ReactNode } from "react";
import Markdown, { type Components, type Options } from "react-markdown";
import remarkGfm from "remark-gfm";
import { Check, Copy } from "lucide-react";
import { useCopyText } from "../lib/hooks";

const MathAnswerText = lazy(() => import("./MathAnswerText"));
const PLAIN_REMARK: Options["remarkPlugins"] = [remarkGfm];
const MATH_RE = /\$\$|\\\[|\\\(/;

function Address({ words, address }: { words: ReactNode; address: string }) {
  const plain = typeof words === "string" ? words : null;
  if (!address || address.startsWith("#")) return <>{words}</>;
  if (plain === "" || plain === address) return <span className="answer-address">{address}</span>;
  return <>{words} <span className="answer-address">({address})</span></>;
}

function CodeBlock({ children }: { children?: ReactNode }) {
  const pre = useRef<HTMLPreElement>(null), { copiedKey, copy } = useCopyText(), copied = copiedKey !== null;
  return (
    <div className="answer-code">
      <pre ref={pre} tabIndex={0}>{children}</pre>
      <button type="button" onClick={() => void copy((pre.current?.textContent ?? "").replace(/\n$/, ""))} aria-label={copied ? "Copied" : "Copy code"} title={copied ? "Copied" : "Copy code"} data-copied={copied || undefined}>
        {copied ? <><Check aria-hidden="true" className="h-3 w-3" /><span>Copied</span></> : <Copy aria-hidden="true" className="h-3 w-3" />}
      </button>
    </div>
  );
}

const showAsWritten = (url: string) => url;
const components: Components = {
  a: ({ href, children }) => <Address words={children} address={href ?? ""} />,
  img: ({ src, alt }) => <Address words={alt ?? ""} address={src ?? ""} />,
  pre: ({ children }) => <CodeBlock>{children}</CodeBlock>,
  table: ({ children }) => <div className="answer-table"><table>{children}</table></div>,
};

export default memo(function AnswerTextBody({ text }: { text: string }) {
  const plain = <Markdown remarkPlugins={PLAIN_REMARK} components={components} urlTransform={showAsWritten}>{text}</Markdown>;
  return (
    <div className="answer-text">
      {MATH_RE.test(text) ? <Suspense fallback={plain}><MathAnswerText text={text} components={components} urlTransform={showAsWritten} /></Suspense> : plain}
    </div>
  );
});
