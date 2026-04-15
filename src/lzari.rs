use anyhow::Result;

const HIST_LEN: usize = 4096;
const MIN_MATCH_LEN: usize = 3;
const MAX_MATCH_LEN: usize = 60;

const ARITH_BITS: u32 = 15;
const QUADRANT1: u32 = 1 << ARITH_BITS;
const QUADRANT2: u32 = QUADRANT1 * 2;
const QUADRANT3: u32 = QUADRANT1 * 3;
const QUADRANT4: u32 = QUADRANT1 * 4;
const MAX_CUM: u32 = QUADRANT1 - 1;
const MAX_CHAR: usize = 256 + MAX_MATCH_LEN - MIN_MATCH_LEN + 1;

struct BitWriter {
    bytes: Vec<u8>,
    current: u8,
    used: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            current: 0,
            used: 0,
        }
    }

    fn push(&mut self, bit: u8) {
        self.current = (self.current << 1) | (bit & 1);
        self.used += 1;
        if self.used == 8 {
            self.bytes.push(self.current);
            self.current = 0;
            self.used = 0;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.used != 0 {
            self.current <<= 8 - self.used;
            self.bytes.push(self.current);
        }
        self.bytes
    }
}

struct BitReader<'a> {
    bytes: &'a [u8],
    index: usize,
}

impl<'a> BitReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, index: 0 }
    }

    fn next(&mut self) -> u32 {
        let bit = if self.index < self.bytes.len() * 8 {
            let byte = self.bytes[self.index / 8];
            let shift = 7 - (self.index % 8);
            ((byte >> shift) & 1) as u32
        } else {
            0
        };
        self.index += 1;
        bit
    }
}

struct Codec {
    high: u32,
    low: u32,
    code: u32,
    shifts: usize,
    char_to_symbol: Vec<usize>,
    symbol_to_char: Vec<usize>,
    sym_cum: Vec<u32>,
    sym_freq: Vec<u32>,
    position_cum: Vec<u32>,
}

impl Codec {
    fn new_encode() -> Self {
        let mut codec = Self::new_common();
        codec.char_to_symbol = (0..MAX_CHAR).map(|i| i + 1).collect();
        codec.sym_cum = (0..=MAX_CHAR).rev().map(|i| i as u32).collect();
        codec
    }

    fn new_decode() -> Self {
        let mut codec = Self::new_common();
        codec.sym_cum = (0..=MAX_CHAR).map(|i| i as u32).collect();
        codec
    }

    fn new_common() -> Self {
        let mut position_cum = vec![0_u32; HIST_LEN + 1];
        let mut acc = 0_u32;
        for i in (1..=HIST_LEN).rev() {
            acc += 10_000 / (200 + i as u32);
            position_cum[i - 1] = acc;
        }

        let mut symbol_to_char = vec![0_usize; MAX_CHAR + 1];
        for i in 1..=MAX_CHAR {
            symbol_to_char[i] = i - 1;
        }

        Self {
            high: QUADRANT4,
            low: 0,
            code: 0,
            shifts: 0,
            char_to_symbol: Vec::new(),
            symbol_to_char,
            sym_cum: Vec::new(),
            sym_freq: {
                let mut freq = vec![1_u32; MAX_CHAR + 1];
                freq[0] = 0;
                freq
            },
            position_cum,
        }
    }

    fn update_model_decode(&mut self, symbol: usize) {
        if self.sym_cum[MAX_CHAR] >= MAX_CUM {
            let mut acc = 0_u32;
            for i in (1..=MAX_CHAR).rev() {
                self.sym_cum[MAX_CHAR - i] = acc;
                let next = (self.sym_freq[i] + 1) / 2;
                self.sym_freq[i] = next;
                acc += next;
            }
            self.sym_cum[MAX_CHAR] = acc;
        }

        let freq = self.sym_freq[symbol];
        let mut new_symbol = symbol;
        while self.sym_freq[new_symbol - 1] == freq {
            new_symbol -= 1;
        }
        if new_symbol != symbol {
            self.symbol_to_char.swap(new_symbol, symbol);
        }
        self.sym_freq[new_symbol] = freq + 1;
        for i in (MAX_CHAR - new_symbol + 1)..=MAX_CHAR {
            self.sym_cum[i] += 1;
        }
    }

    fn update_model_encode(&mut self, symbol: usize) {
        if self.sym_cum[0] >= MAX_CUM {
            let mut acc = 0_u32;
            for i in (1..=MAX_CHAR).rev() {
                self.sym_cum[i] = acc;
                let next = (self.sym_freq[i] + 1) / 2;
                self.sym_freq[i] = next;
                acc += next;
            }
            self.sym_cum[0] = acc;
        }

        let freq = self.sym_freq[symbol];
        let mut new_symbol = symbol;
        while self.sym_freq[new_symbol - 1] == freq {
            new_symbol -= 1;
        }
        if new_symbol != symbol {
            let swap_char = self.symbol_to_char[new_symbol];
            let char = self.symbol_to_char[symbol];
            self.symbol_to_char[new_symbol] = char;
            self.symbol_to_char[symbol] = swap_char;
            self.char_to_symbol[char] = new_symbol;
            self.char_to_symbol[swap_char] = symbol;
        }
        self.sym_freq[new_symbol] += 1;
        for i in 0..new_symbol {
            self.sym_cum[i] += 1;
        }
    }

    fn output_bit(&mut self, writer: &mut BitWriter, mut bit: u8) {
        writer.push(bit);
        bit ^= 1;
        for _ in 0..self.shifts {
            writer.push(bit);
        }
        self.shifts = 0;
    }

    fn encode_char(&mut self, writer: &mut BitWriter, value: usize) {
        let symbol = self.char_to_symbol[value];
        let range = self.high - self.low;
        self.high = self.low + mul_div(range, self.sym_cum[symbol - 1], self.sym_cum[0]);
        self.low += mul_div(range, self.sym_cum[symbol], self.sym_cum[0]);

        loop {
            if self.high <= QUADRANT2 {
                self.output_bit(writer, 0);
            } else if self.low >= QUADRANT2 {
                self.output_bit(writer, 1);
                self.low -= QUADRANT2;
                self.high -= QUADRANT2;
            } else if self.low >= QUADRANT1 && self.high <= QUADRANT3 {
                self.shifts += 1;
                self.low -= QUADRANT1;
                self.high -= QUADRANT1;
            } else {
                break;
            }
            self.low *= 2;
            self.high *= 2;
        }

        self.update_model_encode(symbol);
    }

    fn encode_position(&mut self, writer: &mut BitWriter, position: usize) {
        let range = self.high - self.low;
        self.high = self.low + mul_div(range, self.position_cum[position], self.position_cum[0]);
        self.low += mul_div(range, self.position_cum[position + 1], self.position_cum[0]);

        loop {
            if self.high <= QUADRANT2 {
                self.output_bit(writer, 0);
            } else if self.low >= QUADRANT2 {
                self.output_bit(writer, 1);
                self.low -= QUADRANT2;
                self.high -= QUADRANT2;
            } else if self.low >= QUADRANT1 && self.high <= QUADRANT3 {
                self.shifts += 1;
                self.low -= QUADRANT1;
                self.high -= QUADRANT1;
            } else {
                break;
            }
            self.low *= 2;
            self.high *= 2;
        }
    }

    fn decode_char(&mut self, reader: &mut BitReader<'_>) -> usize {
        let range = self.high - self.low;
        let max_cum_freq = self.sym_cum[MAX_CHAR];
        let n =
            (((self.code - self.low + 1) as u64 * max_cum_freq as u64 - 1) / range as u64) as u32;
        let i = upper_bound(&self.sym_cum, n, 1);
        self.high = self.low + mul_div(range, self.sym_cum[i], max_cum_freq);
        self.low += mul_div(range, self.sym_cum[i - 1], max_cum_freq);
        let symbol = MAX_CHAR + 1 - i;

        loop {
            if self.low < QUADRANT2 {
                if self.low < QUADRANT1 || self.high > QUADRANT3 {
                    if self.high > QUADRANT2 {
                        break;
                    }
                } else {
                    self.low -= QUADRANT1;
                    self.code -= QUADRANT1;
                    self.high -= QUADRANT1;
                }
            } else {
                self.low -= QUADRANT2;
                self.code -= QUADRANT2;
                self.high -= QUADRANT2;
            }
            self.low *= 2;
            self.high *= 2;
            self.code = self.code * 2 + reader.next();
        }

        let value = self.symbol_to_char[symbol];
        self.update_model_decode(symbol);
        value
    }

    fn decode_position(&mut self, reader: &mut BitReader<'_>) -> usize {
        let range = self.high - self.low;
        let max_cum = self.position_cum[0];
        let value =
            (((self.code - self.low + 1) as u64 * max_cum as u64 - 1) / range as u64) as u32;
        let pos = search_descending(&self.position_cum, value) - 1;
        self.high = self.low + mul_div(range, self.position_cum[pos], max_cum);
        self.low += mul_div(range, self.position_cum[pos + 1], max_cum);

        loop {
            if self.low < QUADRANT2 {
                if self.low < QUADRANT1 || self.high > QUADRANT3 {
                    if self.high > QUADRANT2 {
                        return pos;
                    }
                } else {
                    self.low -= QUADRANT1;
                    self.code -= QUADRANT1;
                    self.high -= QUADRANT1;
                }
            } else {
                self.low -= QUADRANT2;
                self.code -= QUADRANT2;
                self.high -= QUADRANT2;
            }
            self.low *= 2;
            self.high *= 2;
            self.code = self.code * 2 + reader.next();
        }
    }
}

pub fn encode(src: &[u8]) -> Vec<u8> {
    if src.is_empty() {
        return Vec::new();
    }

    let mut writer = BitWriter::new();
    let mut codec = Codec::new_encode();
    let max_match = MAX_MATCH_LEN.min(src.len());

    let mut input = vec![b' '; max_match];
    input.extend_from_slice(src);

    let mut pos = max_match;
    while pos < input.len() {
        if let Some((match_pos, match_len)) = find_best_match(&input, pos, max_match) {
            codec.encode_char(&mut writer, 256 - MIN_MATCH_LEN + match_len);
            codec.encode_position(&mut writer, pos - match_pos - 1);
            pos += match_len;
        } else {
            codec.encode_char(&mut writer, input[pos] as usize);
            pos += 1;
        }
    }

    codec.shifts += 1;
    if codec.low < QUADRANT1 {
        codec.output_bit(&mut writer, 0);
    } else {
        codec.output_bit(&mut writer, 1);
    }
    writer.finish()
}

pub fn decode(src: &[u8], out_length: usize) -> Result<Vec<u8>> {
    if out_length == 0 {
        return Ok(Vec::new());
    }

    let mut reader = BitReader::new(src);
    let mut codec = Codec::new_decode();
    for _ in 0..(ARITH_BITS + 2) {
        codec.code = codec.code * 2 + reader.next();
    }

    let mut history = vec![0x20_u8; HIST_LEN - MAX_MATCH_LEN];
    history.extend(vec![0_u8; MAX_MATCH_LEN]);
    let mut hist_pos = HIST_LEN - MAX_MATCH_LEN;
    let mut out = Vec::with_capacity(out_length);

    while out.len() < out_length {
        let value = codec.decode_char(&mut reader);
        if value >= 0x100 {
            let pos = codec.decode_position(&mut reader);
            let length = value - 0x100 + MIN_MATCH_LEN;
            let base = (hist_pos + HIST_LEN - pos - 1) % HIST_LEN;
            for offset in 0..length {
                let byte = history[(base + offset) % HIST_LEN];
                out.push(byte);
                history[hist_pos] = byte;
                hist_pos = (hist_pos + 1) % HIST_LEN;
                if out.len() == out_length {
                    break;
                }
            }
        } else {
            let byte = value as u8;
            out.push(byte);
            history[hist_pos] = byte;
            hist_pos = (hist_pos + 1) % HIST_LEN;
        }
    }

    Ok(out)
}

fn find_best_match(src: &[u8], pos: usize, max_match: usize) -> Option<(usize, usize)> {
    let max_len = max_match.min(src.len().saturating_sub(pos));
    if max_len < MIN_MATCH_LEN {
        return None;
    }

    let hist_start = pos.saturating_sub(HIST_LEN);
    for len in (MIN_MATCH_LEN..=max_len).rev() {
        let pattern = &src[pos..pos + len];
        for candidate in (hist_start..pos).rev() {
            if candidate + len > pos {
                continue;
            }
            if &src[candidate..candidate + len] == pattern {
                return Some((candidate, len));
            }
        }
    }
    None
}

fn mul_div(range: u32, num: u32, den: u32) -> u32 {
    ((range as u64 * num as u64) / den as u64) as u32
}

fn upper_bound(values: &[u32], needle: u32, start: usize) -> usize {
    let mut low = start;
    let mut high = values.len();
    while low < high {
        let mid = (low + high) / 2;
        if needle < values[mid] {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    low
}

fn search_descending(values: &[u32], needle: u32) -> usize {
    let mut c = 1_usize;
    let mut s = values.len() - 1;
    loop {
        let a = (s + c) / 2;
        if values[a] <= needle {
            s = a;
        } else {
            c = a + 1;
        }
        if c >= s {
            break;
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lzari_round_trip() {
        let samples = [
            b"hello hello hello".as_slice(),
            b"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".as_slice(),
            b"The quick brown fox jumps over the quick brown fox jumps over the quick brown fox."
                .as_slice(),
            include_bytes!("main.rs").as_slice(),
        ];

        for sample in samples {
            let compressed = encode(sample);
            let decoded = decode(&compressed, sample.len()).unwrap();
            assert_eq!(decoded, sample);
        }
    }
}
