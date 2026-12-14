// RFC 8785 JSON Canonicalization Scheme (JCS) + strict duplicate-key-rejecting parser.
// Mirrors Rust `core/crates/cloak-core/src/jcs.rs` and Go `handoff/jcs.go`.

export const MAX_JS_SAFE_INTEGER = 9_007_199_254_740_991;

export class JcsError extends Error {
  readonly code: "syntax" | "duplicateKey" | "unsupportedNumber" | "unsupportedType";
  constructor(code: JcsError["code"], message: string) {
    super(message);
    this.name = "JcsError";
    this.code = code;
  }
}

export interface ApprovalBindingV3Payload {
  schemaVersion: number;
  approvalId: string;
  operationKind: string;
  stage: "claimOrFund" | "finalPublish" | "execute" | "configure";
  destination: string;
  artifactOrArgsSha256: string;
  maxCostMicroUsd: number;
  currency: string;
  expiresAtRfc3339: string;
  policyEpoch: number;
  postureHash: string;
  challengeNonce: string;
  approvingPrincipalId: string;
  approvingDeviceId: string;
}

function escapeJcsString(s: string): string {
  let out = '"';
  for (let i = 0; i < s.length; i++) {
    const code = s.charCodeAt(i);
    if (code >= 0xd800 && code <= 0xdbff) {
      const next = i + 1 < s.length ? s.charCodeAt(i + 1) : 0;
      if (next < 0xdc00 || next > 0xdfff) {
        throw new JcsError("syntax", "unpaired high UTF-16 surrogate in JCS string");
      }
      out += s[i] + s[i + 1];
      i++;
      continue;
    }
    if (code >= 0xdc00 && code <= 0xdfff) {
      throw new JcsError("syntax", "unpaired low UTF-16 surrogate in JCS string");
    }
    switch (code) {
      case 0x22: out += '\\"'; break;
      case 0x5c: out += "\\\\"; break;
      case 0x08: out += "\\b"; break;
      case 0x0c: out += "\\f"; break;
      case 0x0a: out += "\\n"; break;
      case 0x0d: out += "\\r"; break;
      case 0x09: out += "\\t"; break;
      default:
        if (code < 0x20) {
          out += "\\u" + code.toString(16).padStart(4, "0");
        } else {
          out += s[i];
        }
    }
  }
  return out + '"';
}

function compareUtf16CodeUnits(a: string, b: string): number {
  const len = Math.min(a.length, b.length);
  for (let i = 0; i < len; i++) {
    const diff = a.charCodeAt(i) - b.charCodeAt(i);
    if (diff !== 0) return diff;
  }
  return a.length - b.length;
}

function serializeJcsValue(value: unknown, depth: number): string {
  if (depth > 64) throw new JcsError("syntax", "JSON nesting depth exceeded");
  if (value === null) return "null";
  switch (typeof value) {
    case "boolean":
      return value ? "true" : "false";
    case "number": {
      if (!Number.isFinite(value)) {
        throw new JcsError("unsupportedNumber", "non-finite number in canonical JSON");
      }
      if (Object.is(value, -0) || value === 0) return "0";
      if (Math.trunc(value) === value && !Number.isSafeInteger(value)) {
        throw new JcsError("unsupportedNumber", `integer outside safe IEEE-754 range: ${value}`);
      }
      return JSON.stringify(value);
    }
    case "string":
      return escapeJcsString(value);
    case "object": {
      if (Array.isArray(value)) {
        const items: string[] = [];
        for (const item of value) {
          if (item === undefined) {
            throw new JcsError("unsupportedType", "undefined element inside canonical JSON array");
          }
          items.push(serializeJcsValue(item, depth + 1));
        }
        return `[${items.join(",")}]`;
      }
      const record = value as Record<string, unknown>;
      const keys = Object.keys(record).filter((k) => record[k] !== undefined).sort(compareUtf16CodeUnits);
      const pairs = keys.map((k) => `${escapeJcsString(k)}:${serializeJcsValue(record[k], depth + 1)}`);
      return `{${pairs.join(",")}}`;
    }
    default:
      throw new JcsError("unsupportedType", `unsupported JCS value type: ${typeof value}`);
  }
}

export function canonicalJcsString(value: unknown): string {
  return serializeJcsValue(value, 0);
}

export function approvalBindingV3SigningPayload(
  binding: ApprovalBindingV3Payload,
  decision: "approved" | "rejected",
): string {
  return `v3|${decision}|${canonicalJcsString(binding)}`;
}

// Strict recursive-descent JSON parser that rejects duplicate object keys and unsafe integers.
export function parseStrictJsonNoDups(raw: string): unknown {
  let pos = 0;
  const len = raw.length;

  const skipWs = () => {
    while (pos < len) {
      const ch = raw.charCodeAt(pos);
      if (ch === 0x20 || ch === 0x09 || ch === 0x0a || ch === 0x0d) pos++;
      else break;
    }
  };

  const parseString = (): string => {
    const start = pos;
    if (raw[pos] !== '"') throw new JcsError("syntax", "expected '\"'");
    pos++;
    while (pos < len) {
      const ch = raw.charCodeAt(pos);
      if (ch === 0x5c) {
        pos += 2;
      } else if (ch === 0x22) {
        pos++;
        try {
          return JSON.parse(raw.slice(start, pos)) as string;
        } catch (err) {
          throw new JcsError("syntax", err instanceof Error ? err.message : "invalid string");
        }
      } else if (ch < 0x20) {
        throw new JcsError("syntax", "unescaped control character in string");
      } else {
        pos++;
      }
    }
    throw new JcsError("syntax", "unterminated string");
  };

  const parseNumber = (): number => {
    const start = pos;
    while (pos < len && /[-+0-9.eE]/.test(raw[pos])) pos++;
    const token = raw.slice(start, pos);
    let parsed: number;
    try {
      parsed = JSON.parse(token) as number;
    } catch {
      throw new JcsError("syntax", `invalid number '${token}'`);
    }
    if (typeof parsed !== "number" || !Number.isFinite(parsed)) {
      throw new JcsError("unsupportedNumber", `non-finite number '${token}'`);
    }
    if (/^-?(?:0|[1-9][0-9]*)$/.test(token)) {
      const bi = BigInt(token);
      if (bi > BigInt(MAX_JS_SAFE_INTEGER) || bi < -BigInt(MAX_JS_SAFE_INTEGER)) {
        throw new JcsError("unsupportedNumber", `unsafe integer '${token}'`);
      }
    }
    return parsed;
  };

  const parseValue = (depth: number): unknown => {
    if (depth > 64) throw new JcsError("syntax", "JSON nesting depth exceeded");
    skipWs();
    if (pos >= len) throw new JcsError("syntax", "unexpected EOF");
    const ch = raw[pos];
    if (ch === "{") {
      pos++;
      const obj: Record<string, unknown> = Object.create(null) as Record<string, unknown>;
      const seen = new Set<string>();
      skipWs();
      if (raw[pos] === "}") { pos++; return obj; }
      for (;;) {
        skipWs();
        const key = parseString();
        if (seen.has(key)) throw new JcsError("duplicateKey", `duplicate JSON object key '${key}'`);
        seen.add(key);
        skipWs();
        if (raw[pos] !== ":") throw new JcsError("syntax", "expected ':'");
        pos++;
        obj[key] = parseValue(depth + 1);
        skipWs();
        if (raw[pos] === ",") { pos++; continue; }
        if (raw[pos] === "}") { pos++; return obj; }
        throw new JcsError("syntax", "expected ',' or '}'");
      }
    }
    if (ch === "[") {
      pos++;
      const arr: unknown[] = [];
      skipWs();
      if (raw[pos] === "]") { pos++; return arr; }
      for (;;) {
        arr.push(parseValue(depth + 1));
        skipWs();
        if (raw[pos] === ",") { pos++; continue; }
        if (raw[pos] === "]") { pos++; return arr; }
        throw new JcsError("syntax", "expected ',' or ']'");
      }
    }
    if (ch === '"') return parseString();
    if (raw.startsWith("true", pos)) { pos += 4; return true; }
    if (raw.startsWith("false", pos)) { pos += 5; return false; }
    if (raw.startsWith("null", pos)) { pos += 4; return null; }
    if (ch === "-" || (ch >= "0" && ch <= "9")) return parseNumber();
    throw new JcsError("syntax", `unexpected character '${ch}'`);
  };

  const result = parseValue(0);
  skipWs();
  if (pos !== len) throw new JcsError("syntax", "trailing characters after JSON value");
  return result;
}
