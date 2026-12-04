use meta_deck_nvenc::Codec;

const H264_NAL_SPS: u8 = 7;
const HEVC_NAL_SPS: u8 = 33;
const H264_HIGH_PROFILES: [u32; 13] =
    [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135];
const MAX_UE_LEADING_ZEROS: u32 = 31;

struct BitReader {
    data: Vec<u8>,
    position: usize,
}

impl BitReader {
    fn new(data: Vec<u8>) -> Self {
        Self { data, position: 0 }
    }

    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.position / 8)?;
        let bit = (byte >> (7 - (self.position % 8))) & 1;
        self.position += 1;
        Some(u32::from(bit))
    }

    fn bits(&mut self, count: u32) -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..count {
            value = (value << 1) | self.bit()?;
        }
        Some(value)
    }

    fn skip(&mut self, count: usize) -> Option<()> {
        self.position += count;
        (self.position <= self.data.len() * 8).then_some(())
    }

    fn flag(&mut self) -> Option<bool> {
        Some(self.bit()? == 1)
    }

    fn ue(&mut self) -> Option<u32> {
        let mut leading_zeros = 0;
        while self.bit()? == 0 {
            leading_zeros += 1;
            if leading_zeros > MAX_UE_LEADING_ZEROS {
                return None;
            }
        }
        let suffix = self.bits(leading_zeros)?;
        Some(((1u64 << leading_zeros) - 1 + u64::from(suffix)) as u32)
    }

    fn se(&mut self) -> Option<i32> {
        let code = i64::from(self.ue()?);
        let value = if code % 2 == 1 {
            (code + 1) / 2
        } else {
            -(code / 2)
        };
        i32::try_from(value).ok()
    }
}

fn nal_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut index = 0;
    while index + 3 <= data.len() {
        if data[index] == 0 && data[index + 1] == 0 && data[index + 2] == 1 {
            starts.push(index + 3);
            index += 3;
        } else {
            index += 1;
        }
    }
    let mut units = Vec::new();
    for (position, &start) in starts.iter().enumerate() {
        let mut end = starts.get(position + 1).map_or(data.len(), |next| next - 3);
        while end > start && data[end - 1] == 0 {
            end -= 1;
        }
        units.push(&data[start..end]);
    }
    units
}

fn rbsp(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len());
    let mut zeros = 0;
    for &byte in payload {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        if byte == 0 {
            zeros += 1;
        } else {
            zeros = 0;
        }
        out.push(byte);
    }
    out
}

fn h264_scaling_list(reader: &mut BitReader, size: usize) -> Option<()> {
    let mut last_scale = 8i32;
    let mut next_scale = 8i32;
    for _ in 0..size {
        if next_scale != 0 {
            let delta_scale = reader.se()?;
            next_scale = (last_scale + delta_scale + 256).rem_euclid(256);
        }
        if next_scale != 0 {
            last_scale = next_scale;
        }
    }
    Some(())
}

fn h264_vui_present(sps: &[u8]) -> Option<bool> {
    let mut reader = BitReader::new(rbsp(sps));
    let profile_idc = reader.bits(8)?;
    reader.skip(8)?;
    reader.skip(8)?;
    reader.ue()?;
    if H264_HIGH_PROFILES.contains(&profile_idc) {
        let chroma_format_idc = reader.ue()?;
        if chroma_format_idc == 3 {
            reader.flag()?;
        }
        reader.ue()?;
        reader.ue()?;
        reader.flag()?;
        if reader.flag()? {
            let lists = if chroma_format_idc != 3 { 8 } else { 12 };
            for index in 0..lists {
                if reader.flag()? {
                    h264_scaling_list(&mut reader, if index < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    reader.ue()?;
    match reader.ue()? {
        0 => {
            reader.ue()?;
        }
        1 => {
            reader.flag()?;
            reader.se()?;
            reader.se()?;
            let cycle = reader.ue()?;
            for _ in 0..cycle {
                reader.se()?;
            }
        }
        _ => {}
    }
    reader.ue()?;
    reader.flag()?;
    reader.ue()?;
    reader.ue()?;
    if !reader.flag()? {
        reader.flag()?;
    }
    reader.flag()?;
    if reader.flag()? {
        for _ in 0..4 {
            reader.ue()?;
        }
    }
    reader.flag()
}

fn hevc_profile_tier_level(reader: &mut BitReader, max_sub_layers_minus1: u32) -> Option<()> {
    reader.skip(2 + 1 + 5 + 32 + 4 + 43 + 1)?;
    reader.skip(8)?;
    let mut profile_present = Vec::new();
    let mut level_present = Vec::new();
    for _ in 0..max_sub_layers_minus1 {
        profile_present.push(reader.flag()?);
        level_present.push(reader.flag()?);
    }
    if max_sub_layers_minus1 > 0 {
        for _ in max_sub_layers_minus1..8 {
            reader.skip(2)?;
        }
    }
    for index in 0..max_sub_layers_minus1 as usize {
        if profile_present[index] {
            reader.skip(88)?;
        }
        if level_present[index] {
            reader.skip(8)?;
        }
    }
    Some(())
}

fn hevc_scaling_list_data(reader: &mut BitReader) -> Option<()> {
    for size_id in 0..4u32 {
        let step = if size_id == 3 { 3 } else { 1 };
        let mut matrix_id = 0;
        while matrix_id < 6 {
            if !reader.flag()? {
                reader.ue()?;
            } else {
                let coef_num = 64.min(1u32 << (4 + (size_id << 1)));
                if size_id > 1 {
                    reader.se()?;
                }
                for _ in 0..coef_num {
                    reader.se()?;
                }
            }
            matrix_id += step;
        }
    }
    Some(())
}

#[derive(Clone, Default)]
struct ShortTermRefPicSet {
    s0: Vec<i32>,
    s1: Vec<i32>,
}

fn hevc_st_ref_pic_set(
    reader: &mut BitReader,
    index: usize,
    sets: &[ShortTermRefPicSet],
) -> Option<ShortTermRefPicSet> {
    let inter_prediction = index != 0 && reader.flag()?;
    if inter_prediction {
        let reference = sets.get(index - 1)?;
        let sign = reader.bit()?;
        let abs_delta = i64::from(reader.ue()?) + 1;
        let delta_rps = i32::try_from(if sign == 1 { -abs_delta } else { abs_delta }).ok()?;
        let count = reference.s0.len() + reference.s1.len();
        let mut use_delta = Vec::with_capacity(count + 1);
        for _ in 0..=count {
            let used = reader.flag()?;
            use_delta.push(if used { true } else { reader.flag()? });
        }
        let negatives = reference.s0.len();
        let mut set = ShortTermRefPicSet::default();
        let use_s0 = &use_delta[..negatives];
        let use_s1 = &use_delta[negatives..count];
        let use_rps = use_delta[count];
        for (delta_poc, used) in reference.s1.iter().zip(use_s1).rev() {
            let delta = delta_poc + delta_rps;
            if delta < 0 && *used {
                set.s0.push(delta);
            }
        }
        if delta_rps < 0 && use_rps {
            set.s0.push(delta_rps);
        }
        for (delta_poc, used) in reference.s0.iter().zip(use_s0) {
            let delta = delta_poc + delta_rps;
            if delta < 0 && *used {
                set.s0.push(delta);
            }
        }
        for (delta_poc, used) in reference.s0.iter().zip(use_s0).rev() {
            let delta = delta_poc + delta_rps;
            if delta > 0 && *used {
                set.s1.push(delta);
            }
        }
        if delta_rps > 0 && use_rps {
            set.s1.push(delta_rps);
        }
        for (delta_poc, used) in reference.s1.iter().zip(use_s1) {
            let delta = delta_poc + delta_rps;
            if delta > 0 && *used {
                set.s1.push(delta);
            }
        }
        return Some(set);
    }
    let negatives = reader.ue()?;
    let positives = reader.ue()?;
    let mut set = ShortTermRefPicSet::default();
    let mut previous = 0i32;
    for _ in 0..negatives {
        previous -= i32::try_from(reader.ue()?).ok()? + 1;
        reader.flag()?;
        set.s0.push(previous);
    }
    previous = 0;
    for _ in 0..positives {
        previous += i32::try_from(reader.ue()?).ok()? + 1;
        reader.flag()?;
        set.s1.push(previous);
    }
    Some(set)
}

fn hevc_vui_present(sps: &[u8]) -> Option<bool> {
    let mut reader = BitReader::new(rbsp(sps));
    reader.skip(4)?;
    let max_sub_layers_minus1 = reader.bits(3)?;
    reader.flag()?;
    hevc_profile_tier_level(&mut reader, max_sub_layers_minus1)?;
    reader.ue()?;
    if reader.ue()? == 3 {
        reader.flag()?;
    }
    reader.ue()?;
    reader.ue()?;
    if reader.flag()? {
        for _ in 0..4 {
            reader.ue()?;
        }
    }
    reader.ue()?;
    reader.ue()?;
    let log2_max_poc_lsb = reader.ue()? + 4;
    let first = if reader.flag()? {
        0
    } else {
        max_sub_layers_minus1
    };
    for _ in first..=max_sub_layers_minus1 {
        reader.ue()?;
        reader.ue()?;
        reader.ue()?;
    }
    for _ in 0..6 {
        reader.ue()?;
    }
    if reader.flag()? && reader.flag()? {
        hevc_scaling_list_data(&mut reader)?;
    }
    reader.flag()?;
    reader.flag()?;
    if reader.flag()? {
        reader.skip(8)?;
        reader.ue()?;
        reader.ue()?;
        reader.flag()?;
    }
    let sets_count = reader.ue()? as usize;
    let mut sets = Vec::with_capacity(sets_count);
    for index in 0..sets_count {
        let set = hevc_st_ref_pic_set(&mut reader, index, &sets)?;
        sets.push(set);
    }
    if reader.flag()? {
        let long_term = reader.ue()?;
        for _ in 0..long_term {
            reader.bits(log2_max_poc_lsb)?;
            reader.flag()?;
        }
    }
    reader.flag()?;
    reader.flag()?;
    reader.flag()
}

pub fn validate_sps(packet: &[u8], codec: Codec) -> bool {
    for unit in nal_units(packet) {
        match codec {
            Codec::H264 => {
                if unit
                    .first()
                    .is_some_and(|header| header & 0x1f == H264_NAL_SPS)
                {
                    return h264_vui_present(&unit[1..]).unwrap_or(false);
                }
            }
            Codec::Hevc => {
                if unit.len() >= 2 && (unit[0] >> 1) & 0x3f == HEVC_NAL_SPS {
                    return hevc_vui_present(&unit[2..]).unwrap_or(false);
                }
            }
            Codec::Av1 => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    struct BitWriter {
        bytes: Vec<u8>,
        bits: usize,
    }

    impl BitWriter {
        fn new() -> Self {
            Self {
                bytes: Vec::new(),
                bits: 0,
            }
        }

        fn bit(&mut self, value: u32) {
            if self.bits.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if value != 0 {
                let last = self.bytes.len() - 1;
                self.bytes[last] |= 1 << (7 - (self.bits % 8));
            }
            self.bits += 1;
        }

        fn bits(&mut self, value: u32, count: u32) {
            for shift in (0..count).rev() {
                self.bit((value >> shift) & 1);
            }
        }

        fn ue(&mut self, value: u32) {
            let code = value + 1;
            let length = 32 - code.leading_zeros();
            self.bits(0, length - 1);
            self.bits(code, length);
        }

        fn se(&mut self, value: i32) {
            let code = if value > 0 {
                (2 * value - 1) as u32
            } else {
                (-2 * value) as u32
            };
            self.ue(code);
        }

        fn finish(mut self) -> Vec<u8> {
            self.bit(1);
            self.bytes
        }
    }

    fn h264_sps(profile_idc: u32, vui: bool) -> Vec<u8> {
        let mut writer = BitWriter::new();
        writer.bits(profile_idc, 8);
        writer.bits(0, 8);
        writer.bits(51, 8);
        writer.ue(0);
        if H264_HIGH_PROFILES.contains(&profile_idc) {
            writer.ue(1);
            writer.ue(0);
            writer.ue(0);
            writer.bit(0);
            writer.bit(1);
            for index in 0..8 {
                if index == 0 {
                    writer.bit(1);
                    writer.se(-8);
                } else {
                    writer.bit(0);
                }
            }
        }
        writer.ue(12);
        writer.ue(2);
        writer.ue(1);
        writer.bit(0);
        writer.ue(119);
        writer.ue(67);
        writer.bit(1);
        writer.bit(1);
        writer.bit(1);
        for value in [0, 0, 0, 4] {
            writer.ue(value);
        }
        writer.bit(u32::from(vui));
        let mut nal = vec![0, 0, 0, 1, 0x67];
        nal.extend(writer.finish());
        nal
    }

    fn hevc_sps(vui: bool) -> Vec<u8> {
        let mut writer = BitWriter::new();
        writer.bits(0, 4);
        writer.bits(0, 3);
        writer.bit(1);
        writer.bits(0, 2);
        writer.bit(0);
        writer.bits(1, 5);
        writer.bits(0x6000_0000, 32);
        writer.bits(0b1001, 4);
        writer.bits(0, 32);
        writer.bits(0, 11);
        writer.bit(0);
        writer.bits(153, 8);
        writer.ue(0);
        writer.ue(1);
        writer.ue(1920);
        writer.ue(1088);
        writer.bit(1);
        for value in [0, 0, 0, 4] {
            writer.ue(value);
        }
        writer.ue(0);
        writer.ue(0);
        writer.ue(4);
        writer.bit(1);
        for value in [1, 0, 0] {
            writer.ue(value);
        }
        for value in [0, 3, 0, 3, 0, 0] {
            writer.ue(value);
        }
        writer.bit(0);
        writer.bit(0);
        writer.bit(1);
        writer.bit(0);
        writer.ue(2);
        writer.ue(1);
        writer.ue(0);
        writer.ue(0);
        writer.bit(1);
        writer.bit(1);
        writer.bit(0);
        writer.ue(0);
        writer.bit(1);
        writer.bit(1);
        writer.bit(0);
        writer.bit(1);
        writer.bit(1);
        writer.bit(u32::from(vui));
        let mut nal = vec![0, 0, 0, 1, 0x42, 0x01];
        nal.extend(writer.finish());
        nal
    }

    #[test]
    fn exp_golomb_round_trips() {
        let mut writer = BitWriter::new();
        for value in [0, 1, 2, 3, 7, 255, 65535] {
            writer.ue(value);
        }
        for value in [0, 1, -1, 5, -9] {
            writer.se(value);
        }
        let mut reader = BitReader::new(writer.finish());
        for value in [0, 1, 2, 3, 7, 255, 65535] {
            assert_eq!(reader.ue(), Some(value));
        }
        for value in [0, 1, -1, 5, -9] {
            assert_eq!(reader.se(), Some(value));
        }
    }

    #[test]
    fn emulation_prevention_bytes_are_removed() {
        assert_eq!(rbsp(&[0, 0, 3, 1, 0, 0, 3, 0]), vec![0, 0, 1, 0, 0, 0]);
    }

    #[test]
    fn h264_vui_flag_is_read_for_main_and_high_profiles() {
        assert!(validate_sps(&h264_sps(77, true), Codec::H264));
        assert!(!validate_sps(&h264_sps(77, false), Codec::H264));
        assert!(validate_sps(&h264_sps(100, true), Codec::H264));
        assert!(!validate_sps(&h264_sps(100, false), Codec::H264));
    }

    #[test]
    fn hevc_vui_flag_is_read_through_the_reference_picture_sets() {
        assert!(validate_sps(&hevc_sps(true), Codec::Hevc));
        assert!(!validate_sps(&hevc_sps(false), Codec::Hevc));
    }

    #[test]
    fn packets_without_sps_or_truncated_sps_fail() {
        assert!(!validate_sps(&[0, 0, 0, 1, 0x65, 0x88], Codec::H264));
        let mut truncated = h264_sps(100, true);
        truncated.truncate(8);
        assert!(!validate_sps(&truncated, Codec::H264));
        assert!(!validate_sps(&[], Codec::Hevc));
    }
}
