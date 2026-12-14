// Smoke test of the Go binding regenerated from swig/libwebp.swig with SWIG 4.x (-go -cgo). The upstream Go binding
// exposes only WebPGetDecoderVersion and WebPGetInfo (see the SWIGGO section of libwebp.swig).
package main

import (
	"fmt"
	"os"

	"libwebpswig/libwebp"
)

func main() {
	fmt.Printf("decoder version %x\n", libwebp.WebPGetDecoderVersion())
	for _, f := range os.Args[1:] {
		data, err := os.ReadFile(f)
		if err != nil {
			panic(err)
		}
		ok, w, h := libwebp.WebPGetInfo(data)
		fmt.Printf("WebPGetInfo(%d bytes) %v %dx%d\n", len(data), ok, w, h)
	}
	ok, w, h := libwebp.WebPGetInfo([]byte("not a webp file"))
	fmt.Printf("WebPGetInfo(garbage) %v %dx%d\n", ok, w, h)
}
