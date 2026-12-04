#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EncodedFrame {
    pub data: Vec<u8>,
    pub frame_index: u64,
    pub idr: bool,
    pub after_ref_frame_invalidation: bool,
}
