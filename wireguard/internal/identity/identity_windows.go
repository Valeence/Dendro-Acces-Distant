// Package identity keeps the WireGuard private key in the current Windows
// account. Only the public key crosses the bridge's output pipe.
package identity

import (
	"errors"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"unsafe"

	"golang.org/x/sys/windows"
	"golang.zx2c4.com/wireguard/wgctrl/wgtypes"
)

var errStorage = errors.New("identity")

const keyName = "wireguard.key.dpapi"

func protect(data []byte, encrypt bool) ([]byte, error) {
	if len(data) == 0 || len(data) > 4096 {
		return nil, errStorage
	}
	in := windows.DataBlob{Size: uint32(len(data)), Data: &data[0]}
	var out windows.DataBlob
	var err error
	if encrypt {
		err = windows.CryptProtectData(&in, nil, nil, 0, nil, windows.CRYPTPROTECT_UI_FORBIDDEN, &out)
	} else {
		err = windows.CryptUnprotectData(&in, nil, nil, 0, nil, windows.CRYPTPROTECT_UI_FORBIDDEN, &out)
	}
	runtime.KeepAlive(data)
	if err != nil {
		return nil, errStorage
	}
	defer windows.LocalFree(windows.Handle(uintptr(unsafe.Pointer(out.Data))))
	bytes := unsafe.Slice(out.Data, int(out.Size))
	defer clear(bytes)
	return append([]byte(nil), bytes...), nil
}

func read(path string) (k wgtypes.Key, err error) {
	meta, err := os.Lstat(path)
	if err != nil {
		return k, err
	}
	if !meta.Mode().IsRegular() || meta.Size() > 4096 {
		return k, errStorage
	}
	f, err := os.Open(path)
	if err != nil {
		return k, err
	}
	defer f.Close()
	encrypted, err := io.ReadAll(io.LimitReader(f, 4097))
	if err != nil {
		return k, errStorage
	}
	data, err := protect(encrypted, false)
	defer clear(data)
	if err != nil || len(data) != len(k) {
		return k, errStorage
	}
	copy(k[:], data)
	if k == (wgtypes.Key{}) {
		return k, errStorage
	}
	return k, nil
}

// Load never replaces a damaged or existing key. The server may already have
// the associated peer registered.
func Load(create bool) (wgtypes.Key, error) {
	root, err := os.UserCacheDir()
	if err != nil || !filepath.IsAbs(root) {
		return wgtypes.Key{}, errStorage
	}
	return loadAt(filepath.Join(root, "DendroApp", "remote"), create)
}
func loadAt(dir string, create bool) (wgtypes.Key, error) {
	path := filepath.Join(dir, keyName)
	if create {
		if err := os.MkdirAll(dir, 0700); err != nil {
			return wgtypes.Key{}, errStorage
		}
	}
	for _, p := range []string{filepath.Dir(dir), dir} {
		info, err := os.Lstat(p)
		if err != nil {
			return wgtypes.Key{}, err
		}
		if !info.IsDir() || info.Mode()&os.ModeSymlink != 0 {
			return wgtypes.Key{}, errStorage
		}
	}
	k, err := read(path)
	if !create || !errors.Is(err, os.ErrNotExist) {
		return k, err
	}
	k, err = wgtypes.GeneratePrivateKey()
	if err != nil {
		return wgtypes.Key{}, errStorage
	}
	defer clear(k[:])
	bytes, err := protect(k[:], true)
	if err != nil {
		return wgtypes.Key{}, err
	}
	tmp, err := os.CreateTemp(dir, ".wg-*.tmp")
	if err != nil {
		return wgtypes.Key{}, errStorage
	}
	defer os.Remove(tmp.Name())
	_, err = tmp.Write(bytes)
	if err == nil {
		err = tmp.Sync()
	}
	if closeErr := tmp.Close(); err == nil {
		err = closeErr
	}
	if err != nil {
		return wgtypes.Key{}, errStorage
	}
	// A hard link promotes the complete encrypted file without replacement.
	if err = os.Link(tmp.Name(), path); err != nil && !errors.Is(err, os.ErrExist) {
		return wgtypes.Key{}, errStorage
	}
	return read(path)
}
