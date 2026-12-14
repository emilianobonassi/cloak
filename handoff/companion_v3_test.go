package main

import (
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"os"
	"path/filepath"
	"testing"
)

func TestApprovalBindingV3MatchesSharedJcsVectors(t *testing.T) {
	raw, err := os.ReadFile(filepath.Join("..", "reference", "fixtures", "jcs-policy-vectors.v1.json"))
	if err != nil {
		t.Fatalf("read shared jcs vectors: %v", err)
	}
	var doc struct {
		Vectors []struct {
			Name          string          `json:"name"`
			Payload       json.RawMessage `json:"payload"`
			CanonicalJSON string          `json:"canonicalJson"`
			SHA256        string          `json:"sha256"`
		} `json:"vectors"`
	}
	if err := json.Unmarshal(raw, &doc); err != nil {
		t.Fatalf("unmarshal vectors: %v", err)
	}
	found := false
	for _, v := range doc.Vectors {
		if v.Name != "approval_binding_v3_claim_and_fund" {
			continue
		}
		found = true
		var b approvalBindingV3
		if err := json.Unmarshal(v.Payload, &b); err != nil {
			t.Fatalf("unmarshal binding: %v", err)
		}
		canon, err := canonicalApprovalBindingV3Bytes(b)
		if err != nil {
			t.Fatalf("canonical bytes: %v", err)
		}
		if string(canon) != v.CanonicalJSON {
			t.Fatalf("canonical mismatch:\ngot:  %s\nwant: %s", string(canon), v.CanonicalJSON)
		}
		sum := sha256.Sum256(canon)
		gotHash := "sha256:" + hex.EncodeToString(sum[:])
		if gotHash != v.SHA256 {
			t.Fatalf("hash mismatch: got %s want %s", gotHash, v.SHA256)
		}

		// Sign and verify with Ed25519 key; tampering policyEpoch or stage must fail.
		pub, priv, err := ed25519.GenerateKey(rand.Reader)
		if err != nil {
			t.Fatalf("keygen: %v", err)
		}
		pubStr := "ed25519-base64:" + base64.StdEncoding.EncodeToString(pub)
		msg := append([]byte("v3|approved|"), canon...)
		sig := "ed25519-base64:" + base64.StdEncoding.EncodeToString(ed25519.Sign(priv, msg))
		if !verifyApprovalBindingV3Signature(pubStr, sig, b, "approved") {
			t.Fatal("expected valid ApprovalBindingV3 signature to verify")
		}
		// Decision-flip replay MUST fail: "approved" signature rejected for "rejected", and bare canon rejected.
		if verifyApprovalBindingV3Signature(pubStr, sig, b, "rejected") {
			t.Fatal("expected decision-flip replay to fail closed")
		}
		bareSig := "ed25519-base64:" + base64.StdEncoding.EncodeToString(ed25519.Sign(priv, canon))
		if verifyApprovalBindingV3Signature(pubStr, bareSig, b, "approved") {
			t.Fatal("expected bare canon signature without decision prefix to fail closed")
		}
		tamperedStage := b
		tamperedStage.Stage = "finalPublish"
		if verifyApprovalBindingV3Signature(pubStr, sig, tamperedStage, "approved") {
			t.Fatal("expected ClaimOrFund signature to fail verification on FinalPublish")
		}
		tamperedEpoch := b
		tamperedEpoch.PolicyEpoch = b.PolicyEpoch + 1
		if verifyApprovalBindingV3Signature(pubStr, sig, tamperedEpoch, "approved") {
			t.Fatal("expected signature to fail verification on PolicyEpoch drift")
		}
	}
	if !found {
		t.Fatal("approval_binding_v3_claim_and_fund vector missing")
	}
}
