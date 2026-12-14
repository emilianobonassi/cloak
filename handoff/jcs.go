package main

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"math/big"
	"sort"
	"strconv"
	"unicode/utf16"
	"unicode/utf8"
)

const maxJcsSafeInteger int64 = (1 << 53) - 1

var (
	errJcsDuplicateKey      = errors.New("duplicate JSON object key rejected")
	errJcsUnsupportedNumber = errors.New("non-finite or unsafe integer in canonical JSON")
	errJcsInvalidSyntax     = errors.New("invalid JSON syntax")
)

type jcsObjectEntry struct {
	key string
	val any
}

type jcsObject []jcsObjectEntry

func compareUTF16CodeUnits(a, b string) int {
	ua := utf16.Encode([]rune(a))
	ub := utf16.Encode([]rune(b))
	n := len(ua)
	if len(ub) < n {
		n = len(ub)
	}
	for i := 0; i < n; i++ {
		if ua[i] < ub[i] {
			return -1
		}
		if ua[i] > ub[i] {
			return 1
		}
	}
	if len(ua) < len(ub) {
		return -1
	}
	if len(ua) > len(ub) {
		return 1
	}
	return 0
}

func parseStrictJSONNoDups(raw []byte) (any, error) {
	if !utf8.Valid(raw) {
		return nil, errJcsInvalidSyntax
	}
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	val, err := decodeStrictValue(dec, 0)
	if err != nil {
		return nil, err
	}
	if _, err := dec.Token(); err != io.EOF {
		return nil, errJcsInvalidSyntax
	}
	return val, nil
}

func decodeStrictValue(dec *json.Decoder, depth int) (any, error) {
	if depth > 64 {
		return nil, errJcsInvalidSyntax
	}
	tok, err := dec.Token()
	if err != nil {
		return nil, fmt.Errorf("%w: %v", errJcsInvalidSyntax, err)
	}
	return decodeFromToken(dec, tok, depth)
}

func decodeFromToken(dec *json.Decoder, tok json.Token, depth int) (any, error) {
	delim, ok := tok.(json.Delim)
	if !ok {
		return tok, nil
	}
	switch delim {
	case '{':
		seen := make(map[string]struct{})
		var entries jcsObject
		for dec.More() {
			kTok, err := dec.Token()
			if err != nil {
				return nil, fmt.Errorf("%w: %v", errJcsInvalidSyntax, err)
			}
			key, ok := kTok.(string)
			if !ok {
				return nil, errJcsInvalidSyntax
			}
			if _, dup := seen[key]; dup {
				return nil, fmt.Errorf("%w: %q", errJcsDuplicateKey, key)
			}
			seen[key] = struct{}{}
			val, err := decodeStrictValue(dec, depth+1)
			if err != nil {
				return nil, err
			}
			entries = append(entries, jcsObjectEntry{key: key, val: val})
		}
		endTok, err := dec.Token()
		if err != nil || endTok != json.Delim('}') {
			return nil, errJcsInvalidSyntax
		}
		return entries, nil
	case '[':
		var arr []any
		for dec.More() {
			val, err := decodeStrictValue(dec, depth+1)
			if err != nil {
				return nil, err
			}
			arr = append(arr, val)
		}
		endTok, err := dec.Token()
		if err != nil || endTok != json.Delim(']') {
			return nil, errJcsInvalidSyntax
		}
		return arr, nil
	default:
		return nil, errJcsInvalidSyntax
	}
}

func writeJcsString(buf *bytes.Buffer, s string) {
	buf.WriteByte('"')
	for _, r := range s {
		switch r {
		case '"':
			buf.WriteString(`\"`)
		case '\\':
			buf.WriteString(`\\`)
		case '\b':
			buf.WriteString(`\b`)
		case '\f':
			buf.WriteString(`\f`)
		case '\n':
			buf.WriteString(`\n`)
		case '\r':
			buf.WriteString(`\r`)
		case '\t':
			buf.WriteString(`\t`)
		default:
			if r < 0x20 {
				fmt.Fprintf(buf, `\u%04x`, r)
			} else {
				buf.WriteRune(r)
			}
		}
	}
	buf.WriteByte('"')
}

func writeJcsNumber(buf *bytes.Buffer, num json.Number) error {
	s := num.String()
	// Exact integer literal check (rejects integers outside ±(2^53 - 1) before float64 precision loss).
	if bi, ok := new(big.Int).SetString(s, 10); ok {
		maxSafe := big.NewInt(maxJcsSafeInteger)
		minSafe := big.NewInt(-maxJcsSafeInteger)
		if bi.Cmp(maxSafe) > 0 || bi.Cmp(minSafe) < 0 {
			return fmt.Errorf("%w: %s", errJcsUnsupportedNumber, s)
		}
		if bi.Sign() == 0 {
			buf.WriteByte('0')
		} else {
			buf.WriteString(bi.String())
		}
		return nil
	}
	f, err := strconv.ParseFloat(s, 64)
	if err != nil || math.IsNaN(f) || math.IsInf(f, 0) {
		return fmt.Errorf("%w: %s", errJcsUnsupportedNumber, s)
	}
	if f == 0 {
		buf.WriteByte('0')
		return nil
	}
	if math.Trunc(f) == f {
		if f > float64(maxJcsSafeInteger) || f < float64(-maxJcsSafeInteger) {
			return fmt.Errorf("%w: %s", errJcsUnsupportedNumber, s)
		}
		buf.WriteString(strconv.FormatInt(int64(f), 10))
		return nil
	}
	buf.WriteString(strconv.FormatFloat(f, 'g', -1, 64))
	return nil
}

func writeJcsValue(buf *bytes.Buffer, v any) error {
	switch x := v.(type) {
	case nil:
		buf.WriteString("null")
	case bool:
		if x {
			buf.WriteString("true")
		} else {
			buf.WriteString("false")
		}
	case json.Number:
		return writeJcsNumber(buf, x)
	case string:
		writeJcsString(buf, x)
	case []any:
		buf.WriteByte('[')
		for i, item := range x {
			if i > 0 {
				buf.WriteByte(',')
			}
			if err := writeJcsValue(buf, item); err != nil {
				return err
			}
		}
		buf.WriteByte(']')
	case jcsObject:
		sorted := append(jcsObject(nil), x...)
		sort.Slice(sorted, func(i, j int) bool {
			return compareUTF16CodeUnits(sorted[i].key, sorted[j].key) < 0
		})
		buf.WriteByte('{')
		for i, entry := range sorted {
			if i > 0 {
				buf.WriteByte(',')
			}
			writeJcsString(buf, entry.key)
			buf.WriteByte(':')
			if err := writeJcsValue(buf, entry.val); err != nil {
				return err
			}
		}
		buf.WriteByte('}')
	default:
		return fmt.Errorf("unsupported JCS value type %T", v)
	}
	return nil
}

// canonicalJCSBytes parses raw JSON strictly (rejecting duplicate keys and unsafe integers)
// and emits RFC 8785 JCS canonical UTF-8 bytes matching Rust `cloak_core::jcs::canonical_jcs_bytes`.
func canonicalJCSBytes(raw []byte) ([]byte, error) {
	val, err := parseStrictJSONNoDups(raw)
	if err != nil {
		return nil, err
	}
	var buf bytes.Buffer
	if err := writeJcsValue(&buf, val); err != nil {
		return nil, err
	}
	return buf.Bytes(), nil
}

func canonicalJCSFromStruct(v any) ([]byte, error) {
	var rawBuf bytes.Buffer
	enc := json.NewEncoder(&rawBuf)
	enc.SetEscapeHTML(false)
	if err := enc.Encode(v); err != nil {
		return nil, err
	}
	return canonicalJCSBytes(bytes.TrimSuffix(rawBuf.Bytes(), []byte{'\n'}))
}
