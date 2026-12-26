import type { TextareaHTMLAttributes } from "react";
import { Code } from "./Code";

/** A JSON textarea with its colors behind it, as the table editor's JSON panel draws them. */
export function JsonInput({ value, className = "", ...props }: TextareaHTMLAttributes<HTMLTextAreaElement> & { value: string }) {
  return (
    <div className={`jed json-input ${className}`}>
      <div className="jstack">
        <pre className="jhl" aria-hidden="true">
          <Code code={value} engine="json" />
          {"\n"}
        </pre>
        <textarea className="jta" spellCheck={false} autoCapitalize="off" autoCorrect="off" value={value} {...props} />
      </div>
    </div>
  );
}
