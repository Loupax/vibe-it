package puzzle

import (
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
)

const appPepper = "regle-jam-v1::secret-keystream"

// Secret holds the hidden puzzle answers.
// Legacy encrypted secrets that also include a "target" field remain readable
// because json.Unmarshal ignores unknown fields.
type Secret struct {
	Jammers []string `json:"jammers"`
}

func fnv1a32(data []byte) uint32 {
	var h uint32 = 0x811c9dc5
	for _, b := range data {
		h ^= uint32(b)
		h *= 0x01000193
	}
	return h
}

func keystream(puzzleID string, nonce []byte, length int) []byte {
	prefix := []byte(appPepper + "|" + puzzleID + "|")
	seedMat := make([]byte, len(prefix)+len(nonce))
	copy(seedMat, prefix)
	copy(seedMat[len(prefix):], nonce)

	a := fnv1a32(seedMat)
	out := make([]byte, length)
	for i := 0; i < length; i++ {
		a += 0x6d2b79f5
		t := (a ^ (a >> 15)) * (1 | a)
		t = (t + ((t ^ (t >> 7)) * (61 | t))) ^ t
		val := t ^ (t >> 14)
		out[i] = byte((val >> (uint(i&3) * 8)) & 0xff)
	}
	return out
}

// EncryptSecret encrypts jammers with a random 8-byte nonce (or the provided
// 8-byte nonce when non-nil) into a base64 string matching template.html.
func EncryptSecret(puzzleID string, jammers []string, nonce []byte) (string, error) {
	if nonce == nil {
		nonce = make([]byte, 8)
		if _, err := rand.Read(nonce); err != nil {
			return "", fmt.Errorf("read nonce: %w", err)
		}
	}
	if len(nonce) != 8 {
		return "", errors.New("nonce must be 8 bytes")
	}

	payload, err := json.Marshal(Secret{Jammers: jammers})
	if err != nil {
		return "", err
	}
	ks := keystream(puzzleID, nonce, len(payload))
	out := make([]byte, 8+len(payload))
	copy(out[:8], nonce)
	for i := range payload {
		out[8+i] = payload[i] ^ ks[i]
	}
	return base64.StdEncoding.EncodeToString(out), nil
}

// DecryptSecret decrypts a base64 secret payload created by EncryptSecret.
func DecryptSecret(puzzleID, secretB64 string) (Secret, error) {
	raw, err := base64.StdEncoding.DecodeString(secretB64)
	if err != nil {
		return Secret{}, fmt.Errorf("decode base64: %w", err)
	}
	if len(raw) < 9 {
		return Secret{}, errors.New("invalid secret payload")
	}
	nonce, ct := raw[:8], raw[8:]
	ks := keystream(puzzleID, nonce, len(ct))
	pt := make([]byte, len(ct))
	for i := range ct {
		pt[i] = ct[i] ^ ks[i]
	}
	var s Secret
	if err := json.Unmarshal(pt, &s); err != nil {
		return Secret{}, fmt.Errorf("unmarshal secret: %w", err)
	}
	return s, nil
}
