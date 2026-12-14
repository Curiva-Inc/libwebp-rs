//! Rust port of upstream's tests/bit_test.c (the VP8 boolean bit-writer round trip). It cannot link against the
//! public C API (it includes src/utils/bit_writer_utils.h), so it is ported to run against the Rust
//! `VP8BitWriter`. The assertions are the upstream ones (same generator, same reader); where the C program only
//! prints "Test1: OK" and always exits with 0, this test fails if the round trip does not hold.

use webp::utils::bit_writer::VP8BitWriter;

// Super-simplified BitReader from libwebp-decode (as in bit_test.c).
struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    eof: bool,
    range: u32,
    value: u32,
    left: i32,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Reader {
            buf,
            pos: 1,
            eof: false,
            range: 255 - 1,
            value: (buf[0] as u32) << 8,
            left: 0,
        }
    }

    fn get_bit(&mut self, prob: i32) -> u32 {
        let split = (self.range * prob as u32) >> 8;
        let bit = ((self.value >> 8) > split) as u32;
        if bit != 0 {
            self.range -= split + 1;
            self.value -= (split + 1) << 8;
        } else {
            self.range = split;
        }
        while self.range < 127 {
            self.value <<= 1;
            self.left += 1;
            if self.left > 0 {
                self.eof = self.pos >= self.buf.len();
                if !self.eof {
                    self.value |= (self.buf[self.pos] as u32) << self.left;
                    self.pos += 1;
                    self.left -= 8;
                }
            }
            self.range = (self.range << 1) + 1;
        }
        bit
    }

    fn get_value(&mut self, bits: i32) -> u32 {
        let mut v = 0u32;
        for _ in 0..bits {
            v = 2 * v + self.get_bit(128); // C: v += v + VP8GetBit(...)
        }
        v
    }
}

const MAX_TEST1: i32 = 10000;

#[test]
fn test1_bit_writer_round_trip() {
    let (mut bw, ok) = VP8BitWriter::init(20);
    assert!(ok);
    let mut last = -1;
    for i in 1..MAX_TEST1 {
        let n = 1 + (i % 23);
        let v = ((i as i64 * 37) % (1i64 << n)) as u32;
        let p = 1 + (i % 254);
        let b = (i / 7) & 1;
        bw.put_bits(v, n);
        bw.put_bit(b, p);
        // `bw.error` of the C struct.
        if bw.error {
            break;
        }
        last = i;
    }
    let bits = bw.finish().to_vec();
    assert!(last > 0);
    let mut br = Reader::new(&bits);
    for i in 1..=last {
        let n = 1 + (i % 23);
        let v = ((i as i64 * 37) % (1i64 << n)) as u32;
        let p = 1 + (i % 254);
        let b = (i / 7) & 1;
        let read_v = br.get_value(n);
        let read_b = br.get_bit(p);
        assert!(
            read_v == v && read_b == b as u32,
            "Error! pos: {i} / {last}  val:{read_v} / {v} b:{read_b} / {b}"
        );
    }
    println!("Test1: OK (last = {last})");
}
