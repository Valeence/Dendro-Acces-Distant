package main

// Local-only, in-memory display for the compiled Windows WebView test. Only a
// synthetic chart produced by Dendro Écran. Never captures or dispatches input.
import (
	"bufio"
	"bytes"
	"crypto/ed25519"
	"crypto/rand"
	_ "embed"
	"encoding/binary"
	"encoding/json"
	"golang.org/x/crypto/ssh"
	"io"
	"regexp"
	"strconv"
	"strings"
	"time"
)

//go:embed testdata/screen.h264
var chart []byte

//go:embed testdata/screen.hevc
var ultraChart []byte

var chartArgs = regexp.MustCompile(`^((?:ultra|rapid|quality|fluid)(?:\.(desktop|stream)\.([1-9][0-9]{2,4})\.([1-9][0-9]{2,4}))?) test (0|32)$`)

func testDisplay(channel ssh.Channel, profile, display string) {
	send := func(tag byte, b []byte) bool {
		var header [5]byte
		header[0] = tag
		binary.BigEndian.PutUint32(header[1:], uint32(len(b)))
		if _, err := channel.Write(header[:]); err != nil {
			return false
		}
		if len(b) == 0 {
			return true
		}
		_, err := channel.Write(b)
		return err == nil
	}
	nonce := make([]byte, 32)
	if _, err := rand.Read(nonce); err != nil || !send('C', nonce) {
		return
	}
	proof := make([]byte, 96)
	if _, err := io.ReadFull(channel, proof); err != nil {
		return
	}
	grant.Lock()
	valid := len(grant.key) == 51 && bytes.Equal(grant.key[19:], proof[:32])
	grant.Unlock()
	message := append([]byte("Dendro local display v1\n"+profile+"\n192.168.9.7\ntest\n"+display+"\n"), nonce...)
	if !valid || !ed25519.Verify(proof[:32], message, proof[32:]) {
		send('E', []byte("paired"))
		return
	}
	parts := strings.Split(profile, ".")
	rate := 60
	if parts[0] == "rapid" || parts[0] == "ultra" {
		rate = 120
	}
	id, _ := strconv.Atoi(display)
	info := map[string]any{"width": 640, "height": 360, "display": id, "diagnostic": true, "packed": false, "fps": rate, "bitrate": 8000000, "localCursor": false,
		"screens": []map[string]int{{"id": id, "width": 640, "height": 360}}}
	frame := chart
	if parts[0] == "ultra" {
		info["codec"] = "hevc"
		frame = ultraChart
	}
	revision := 0
	ack := "ack"
	header := func(w, h string) bool {
		if len(parts) == 4 {
			width, _ := strconv.Atoi(w)
			height, _ := strconv.Atoi(h)
			if width < 128 || width > 16384 || height < 128 || height > 16384 {
				return false
			}
			kind := "chart"
			if parts[1] == "stream" {
				kind = "stream"
			}
			info["resize"] = map[string]any{"revision": revision, "width": width, "height": height, "kind": kind}
			ack = "ack " + strconv.Itoa(revision)
		}
		raw, err := json.Marshal(info)
		return err == nil && send('I', raw) && send('K', frame)
	}
	w, h := "", ""
	if len(parts) == 4 {
		w, h = parts[2], parts[3]
	}
	if !header(w, h) {
		return
	}
	// Match the Mac's three-frame window. Timing from the ACK instead of
	// from a clock would add a full round trip to every frame interval.
	clock := time.NewTicker(time.Second / time.Duration(rate))
	defer clock.Stop()
	for i := 0; i < 2; i++ {
		<-clock.C
		if !send('K', frame) {
			return
		}
	}
	scanner := bufio.NewScanner(io.LimitReader(channel, 8192))
	for scanner.Scan() {
		if scanner.Text() == "ping" {
			continue
		}
		if len(parts) == 4 && strings.HasPrefix(scanner.Text(), "size ") {
			fields := strings.Split(scanner.Text(), " ")
			revision++
			if len(fields) != 4 || fields[1] != strconv.Itoa(revision) || !header(fields[2], fields[3]) {
				return
			}
			continue
		}
		if scanner.Text() != ack {
			if strings.HasPrefix(scanner.Text(), "ack ") {
				continue
			}
			return
		}
		<-clock.C
		if !send('K', frame) {
			return
		}
	}
}
