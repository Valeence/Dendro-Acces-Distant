// Explicit local provisioning, also useful before the first installation.
// This command never reads or writes an unencrypted key outside this process.
package main

import (
	"fmt"
	"os"

	"dendro.local/wireguard/internal/identity"
)

func main() {
	k, err := identity.Load(true)
	if err != nil {
		fmt.Fprintln(os.Stderr, "Dendro: identité WireGuard indisponible")
		os.Exit(1)
	}
	defer clear(k[:])
	fmt.Println(k.PublicKey().String())
}
