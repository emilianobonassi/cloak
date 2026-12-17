//go:build !cloakqemu

package main

import (
	"errors"
	"os"

	"golang.org/x/sys/unix"
)

const port = 41370

func openChannel() (*os.File, error) {
	if err := modules("virtio-rng", "vsock", "vmw_vsock_virtio_transport_common", "vmw_vsock_virtio_transport"); err != nil {
		return nil, err
	}
	listener, err := unix.Socket(unix.AF_VSOCK, unix.SOCK_STREAM|unix.SOCK_CLOEXEC, 0)
	if err != nil {
		return nil, err
	}
	defer unix.Close(listener)
	if err = unix.Bind(listener, &unix.SockaddrVM{CID: unix.VMADDR_CID_ANY, Port: port}); err != nil {
		return nil, err
	}
	if err = unix.Listen(listener, 1); err != nil {
		return nil, err
	}
	fd, peer, err := unix.Accept4(listener, unix.SOCK_CLOEXEC)
	if err != nil {
		return nil, err
	}
	host, ok := peer.(*unix.SockaddrVM)
	if !ok || host.CID != unix.VMADDR_CID_HOST {
		_ = unix.Close(fd)
		return nil, errors.New("wrong peer")
	}
	return os.NewFile(uintptr(fd), "host"), nil
}
