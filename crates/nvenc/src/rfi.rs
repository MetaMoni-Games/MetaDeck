use tracing::{debug, error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InvalidationPlan {
    Unsupported,
    AlreadyDone,
    InvalidRange,
    TooLarge,
    Invalidate { first_frame: u64, last_frame: u64 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ReferenceInvalidation {
    pub last_encoded_frame_index: u64,
    pub needs_confirmation: bool,
    pub last_range: (u64, u64),
}

impl ReferenceInvalidation {
    pub(crate) fn plan(
        &mut self,
        first_frame: u64,
        last_frame: u64,
        rfi_supported: bool,
        ref_frames_in_dpb: u32,
    ) -> InvalidationPlan {
        if !rfi_supported {
            return InvalidationPlan::Unsupported;
        }

        if first_frame >= self.last_range.0 && last_frame <= self.last_range.1 {
            debug!("NvEnc: rfi request {first_frame}-{last_frame} already done");
            return InvalidationPlan::AlreadyDone;
        }

        self.needs_confirmation = true;

        if last_frame < first_frame {
            error!("NvEnc: invaid rfi request {first_frame}-{last_frame}, generating IDR");
            return InvalidationPlan::InvalidRange;
        }

        debug!(
            "NvEnc: rfi request {first_frame}-{last_frame} expanding to last encoded frame {}",
            self.last_encoded_frame_index
        );
        let last_frame = self.last_encoded_frame_index;

        self.last_range = (first_frame, last_frame);

        let span = last_frame.wrapping_sub(first_frame).wrapping_add(1);
        if span >= u64::from(ref_frames_in_dpb) {
            debug!("NvEnc: rfi request too large, generating IDR");
            return InvalidationPlan::TooLarge;
        }

        InvalidationPlan::Invalidate {
            first_frame,
            last_frame,
        }
    }

    pub(crate) fn frame_encoded(&mut self, frame_index: u64) -> bool {
        let confirmation = self.needs_confirmation;
        if confirmation {
            self.needs_confirmation = false;
        }
        self.last_encoded_frame_index = frame_index;
        confirmation
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_after_frames(last_encoded: u64) -> ReferenceInvalidation {
        let mut state = ReferenceInvalidation::default();
        state.frame_encoded(last_encoded);
        state
    }

    #[test]
    fn unsupported_encoder_never_plans_invalidation() {
        let mut state = state_after_frames(10);
        assert_eq!(state.plan(3, 4, false, 5), InvalidationPlan::Unsupported);
        assert!(!state.needs_confirmation);
    }

    #[test]
    fn range_expands_to_last_encoded_frame() {
        let mut state = state_after_frames(12);
        assert_eq!(
            state.plan(10, 11, true, 5),
            InvalidationPlan::Invalidate {
                first_frame: 10,
                last_frame: 12
            }
        );
        assert!(state.needs_confirmation);
        assert_eq!(state.last_range, (10, 12));
    }

    #[test]
    fn repeated_request_inside_last_range_is_already_done() {
        let mut state = state_after_frames(12);
        state.plan(10, 11, true, 5);
        state.frame_encoded(13);
        assert_eq!(state.plan(10, 12, true, 5), InvalidationPlan::AlreadyDone);
        assert_eq!(state.plan(11, 11, true, 5), InvalidationPlan::AlreadyDone);
    }

    #[test]
    fn range_not_smaller_than_dpb_requires_idr() {
        let mut state = state_after_frames(20);
        assert_eq!(state.plan(16, 17, true, 5), InvalidationPlan::TooLarge);
        assert!(state.needs_confirmation);
    }

    #[test]
    fn request_ending_before_it_starts_is_invalid() {
        let mut state = state_after_frames(20);
        assert_eq!(state.plan(9, 8, true, 5), InvalidationPlan::InvalidRange);
        assert!(state.needs_confirmation);
    }

    #[test]
    fn request_beyond_last_encoded_frame_wraps_like_unsigned_arithmetic() {
        let mut state = state_after_frames(5);
        assert_eq!(state.plan(9, 10, true, 5), InvalidationPlan::TooLarge);
    }

    #[test]
    fn confirmation_is_reported_once() {
        let mut state = state_after_frames(12);
        state.plan(10, 11, true, 5);
        assert!(state.frame_encoded(13));
        assert!(!state.frame_encoded(14));
        assert_eq!(state.last_encoded_frame_index, 14);
    }

    #[test]
    fn initial_range_covers_only_frame_zero() {
        let mut state = ReferenceInvalidation::default();
        assert_eq!(state.plan(0, 0, true, 5), InvalidationPlan::AlreadyDone);
    }
}
