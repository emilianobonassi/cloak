// The execution guest starts once, accepts one approved snapshot from the host,
// and exits. It has no access to the user's project, accounts or application.
package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	"golang.org/x/sys/unix"
)

const port = 41370
const maxRequest = 16 << 20

type file struct {
	Path string `json:"path"`
	Text string `json:"text"`
	Hash string `json:"hash"`
}

type job struct {
	Version  uint8
	Run      string
	Snapshot string
	Files    []file
	Argv     []string
}

type packet struct {
	Kind      string `json:"kind"`
	Version   uint8  `json:"version"`
	Run       string `json:"run"`
	Snapshot  string `json:"snapshot"`
	Code      int    `json:"code"`
	TimedOut  bool   `json:"timeout"`
	Truncated bool   `json:"truncated"`
	Output    string `json:"output"`
}

type excerpt struct {
	buf       bytes.Buffer
	truncated bool
}

func (out *excerpt) Write(p []byte) (int, error) {
	n := min(len(p), (32<<10)-out.buf.Len())
	out.buf.Write(p[:n])
	if n < len(p) {
		out.truncated = true
	}
	return len(p), nil
}

func send(w io.Writer, p packet) error {
	p.Version = 1
	buf, err := json.Marshal(p)
	if err != nil {
		return err
	}
	if err = binary.Write(w, binary.BigEndian, uint32(len(buf))); err != nil {
		return err
	}
	_, err = w.Write(buf)
	return err
}

func stage(files []file) error {
	for _, f := range files {
		sha := sha256.Sum256([]byte(f.Text))
		if f.Path == "." || !fs.ValidPath(f.Path) || strings.HasPrefix(f.Path, ".") || strings.Contains(f.Path, "/.") ||
			strings.ContainsAny(f.Path, "\\\x00") || hex.EncodeToString(sha[:]) != f.Hash {
			return errors.New("invalid snapshot")
		}
		name := filepath.Join("/work", f.Path)
		if err := os.MkdirAll(filepath.Dir(name), 0755); err != nil {
			return err
		}
		dst, err := os.OpenFile(name, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0444)
		if err != nil {
			return err
		}
		_, err = io.WriteString(dst, f.Text)
		if closeErr := dst.Close(); closeErr != nil {
			return closeErr
		}
		if err != nil {
			return err
		}
	}
	return nil
}

func serve(channel *os.File) error {
	if err := send(channel, packet{Kind: "ready"}); err != nil {
		return err
	}
	var size uint32
	if err := binary.Read(channel, binary.BigEndian, &size); err != nil {
		return err
	}
	if size > maxRequest {
		return errors.New("too large")
	}
	var request job
	decoder := json.NewDecoder(io.LimitReader(channel, int64(size)))
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(&request); err != nil {
		return err
	}
	if request.Version != 1 || len(request.Argv) < 2 || len(request.Run) == 0 || len(request.Snapshot) != 64 || len(request.Files) == 0 {
		return errors.New("invalid request")
	}
	if err := stage(request.Files); err != nil {
		return err
	}
	argv := request.Argv
	switch argv[0] {
	case "notebook":
		argv = []string{"/python/bin/python3.12", "-I", "-B", "-u", "/work/session.py"}
	case "node":
		argv[0] = "/usr/local/bin/node"
	case "grep", "wc", "sha256sum", "diff":
		argv = append([]string{"/usr/bin/busybox"}, argv...)
	default:
		return errors.New("unknown command")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, argv[0], argv[1:]...)
	cmd.Dir = "/work"
	cmd.Env = []string{"HOME=/tmp", "TMPDIR=/tmp", "PATH=/usr/local/bin:/usr/bin", "LANG=C.UTF-8", "TZ=UTC"}
	cmd.SysProcAttr = &syscall.SysProcAttr{Credential: &syscall.Credential{Uid: 65534, Gid: 65534}, Setpgid: true}
	cmd.WaitDelay = 250 * time.Millisecond
	out := &excerpt{}
	cmd.Stdout, cmd.Stderr = out, out
	if err := cmd.Start(); err != nil {
		return err
	}
	response := packet{Kind: "running", Run: request.Run, Snapshot: request.Snapshot}
	if err := send(channel, response); err != nil {
		return err
	}
	err := cmd.Wait()
	response.Kind = "exit"
	response.Code = cmd.ProcessState.ExitCode()
	response.TimedOut = ctx.Err() != nil
	response.Truncated = out.truncated || errors.Is(err, exec.ErrWaitDelay)
	response.Output = strings.ToValidUTF8(out.buf.String(), "\uFFFD")
	return send(channel, response)
}

func boot() error {
	for _, kind := range []string{"devtmpfs", "proc", "sysfs"} {
		path := map[string]string{"devtmpfs": "/dev", "proc": "/proc", "sysfs": "/sys"}[kind]
		if err := unix.Mount(kind, path, kind, 0, ""); err != nil {
			return fmt.Errorf("%s: %w", kind, err)
		}
	}
	for _, name := range []string{"virtio-rng", "vsock", "vmw_vsock_virtio_transport_common", "vmw_vsock_virtio_transport"} {
		mod, err := os.ReadFile("/usr/lib/modules/" + name + ".ko")
		if err != nil {
			return err
		}
		if err = unix.InitModule(mod, ""); err != nil && !errors.Is(err, unix.EEXIST) {
			return fmt.Errorf("%s: %w", name, err)
		}
	}
	listener, err := unix.Socket(unix.AF_VSOCK, unix.SOCK_STREAM|unix.SOCK_CLOEXEC, 0)
	if err != nil {
		return err
	}
	defer unix.Close(listener)
	if err = unix.Bind(listener, &unix.SockaddrVM{CID: unix.VMADDR_CID_ANY, Port: port}); err != nil {
		return err
	}
	if err = unix.Listen(listener, 1); err != nil {
		return err
	}
	fd, peer, err := unix.Accept4(listener, unix.SOCK_CLOEXEC)
	if err != nil {
		return err
	}
	channel := os.NewFile(uintptr(fd), "host")
	defer channel.Close()
	if peer.(*unix.SockaddrVM).CID != unix.VMADDR_CID_HOST {
		return errors.New("wrong peer")
	}
	if err = serve(channel); err != nil {
		_ = send(channel, packet{Kind: "error"})
		return err
	}
	// Let the host drain the final frame before it destroys the guest.
	_, _ = channel.Read(make([]byte, 1))
	return nil
}

func main() {
	if os.Getpid() != 1 {
		return
	}
	if err := boot(); err != nil {
		fmt.Fprintln(os.Stderr, "Cloak check boot:", err)
	}
	time.Sleep(100 * time.Millisecond)
	_ = unix.Reboot(unix.LINUX_REBOOT_CMD_POWER_OFF)
	for {
		unix.Pause()
	}
}
