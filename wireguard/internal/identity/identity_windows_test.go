package identity

import (
	"bytes"
	"os"
	"path/filepath"
	"testing"
)

func TestProtectedIdentity(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "remote")
	if _, err := loadAt(dir, false); !os.IsNotExist(err) {
		t.Fatal("read created a key")
	}
	k, err := loadAt(dir, true)
	if err != nil {
		t.Fatal(err)
	}
	k2, err := loadAt(dir, true)
	if err != nil || k != k2 {
		t.Fatal("key changed")
	}
	file := filepath.Join(dir, keyName)
	data, err := os.ReadFile(file)
	if err != nil || bytes.Contains(data, k[:]) || bytes.Contains(data, []byte(k.String())) {
		t.Fatal("storage")
	}
	if err = os.WriteFile(file, []byte("damaged"), 0600); err != nil {
		t.Fatal(err)
	}
	if _, err = loadAt(dir, true); err == nil {
		t.Fatal("corrupt key replaced")
	}
}
