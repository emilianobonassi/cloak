import type { ReactNode } from "react";
import { LabeledBox } from "./primitives";

export const Pane = ({ title, children }: { title: string; children: ReactNode }) => (
  <LabeledBox label={title} boxed={false} className="min-w-0">{children}</LabeledBox>
);
export const MessageText = ({ text }: { text: string }) => <p dir="auto" className="whitespace-pre-wrap [overflow-wrap:anywhere] text-[13px] leading-relaxed">{text}</p>;
export const WordingPanes = ({ original, rewritten }: { original: string; rewritten: ReactNode }) => (
  <div className="grid gap-3 @4xl:grid-cols-2"><Pane title="Original"><MessageText text={original} /></Pane><Pane title="Rewritten">{rewritten}</Pane></div>
);
