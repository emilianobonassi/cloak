//go:build cloakqemu

package main

import (
	"errors"
	"os"
	"strings"
	"time"
)

// The binary port is separate from the console. The kernel can assign any
// controller number and finish discovery after PID 1 starts.
func openChannel() (*os.File, error) {
	if err := modules("virtio-rng"); err != nil {
		return nil, err
	}
	const root = "/sys/class/virtio-ports/"
	for deadline := time.Now().Add(6 * time.Second); time.Now().Before(deadline); time.Sleep(40 * time.Millisecond) {
		ports, _ := os.ReadDir(root)
		for _, port := range ports {
			value, err := os.ReadFile(root + port.Name() + "/name")
			if err == nil && strings.TrimRight(string(value), "\n\x00") == "sh.regents.cloak.check" {
				return os.OpenFile("/dev/"+port.Name(), os.O_RDWR, 0)
			}
		}
	}
	return nil, errors.New("private check channel unavailable")
}
