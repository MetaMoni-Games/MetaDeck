use crate::constants::{
    AMF_VARIANT_BOOL, AMF_VARIANT_EMPTY, AMF_VARIANT_INT64, AMF_VARIANT_INTERFACE,
    AMF_VARIANT_RATE, AMF_VARIANT_SIZE,
};
use crate::ffi::{AmfInterface, AmfRate, AmfSize, AmfVariant, AmfVariantValue};

fn variant(kind: i64, value: AmfVariantValue) -> AmfVariant {
    let mut variant = empty();
    variant.kind = i32::try_from(kind).expect("variant kinds are small enum values");
    variant.value = value;
    variant
}

pub fn empty() -> AmfVariant {
    AmfVariant {
        kind: i32::try_from(AMF_VARIANT_EMPTY).expect("variant kinds are small enum values"),
        value: AmfVariantValue { raw: [0, 0] },
    }
}

pub fn int64(value: i64) -> AmfVariant {
    let mut result = variant(AMF_VARIANT_INT64, AmfVariantValue { raw: [0, 0] });
    result.value.int64_value = value;
    result
}

pub fn boolean(value: bool) -> AmfVariant {
    let mut result = variant(AMF_VARIANT_BOOL, AmfVariantValue { raw: [0, 0] });
    result.value.bool_value = u8::from(value);
    result
}

pub fn size(width: i32, height: i32) -> AmfVariant {
    let mut result = variant(AMF_VARIANT_SIZE, AmfVariantValue { raw: [0, 0] });
    result.value.size_value = AmfSize { width, height };
    result
}

pub fn rate(num: u32, den: u32) -> AmfVariant {
    let mut result = variant(AMF_VARIANT_RATE, AmfVariantValue { raw: [0, 0] });
    result.value.rate_value = AmfRate { num, den };
    result
}

pub fn interface(value: *mut AmfInterface) -> AmfVariant {
    let mut result = variant(AMF_VARIANT_INTERFACE, AmfVariantValue { raw: [0, 0] });
    result.value.interface = value;
    result
}

pub fn as_int64(value: &AmfVariant) -> i64 {
    unsafe { value.value.int64_value }
}

pub fn as_bool(value: &AmfVariant) -> bool {
    unsafe { value.value.bool_value != 0 }
}

pub fn as_interface(value: &AmfVariant) -> *mut AmfInterface {
    unsafe { value.value.interface }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constructors_set_kind_and_value() {
        let value = int64(-7);
        assert_eq!(i64::from(value.kind), AMF_VARIANT_INT64);
        assert_eq!(as_int64(&value), -7);

        let value = boolean(true);
        assert_eq!(i64::from(value.kind), AMF_VARIANT_BOOL);
        assert!(as_bool(&value));
        assert_eq!(unsafe { value.value.raw }, [1, 0]);

        let value = size(1920, 1080);
        assert_eq!(i64::from(value.kind), AMF_VARIANT_SIZE);
        assert_eq!(
            unsafe { value.value.size_value },
            AmfSize {
                width: 1920,
                height: 1080
            }
        );

        let value = rate(60000, 1001);
        assert_eq!(i64::from(value.kind), AMF_VARIANT_RATE);
        assert_eq!(
            unsafe { value.value.rate_value },
            AmfRate {
                num: 60000,
                den: 1001
            }
        );
    }

    #[test]
    fn empty_variant_is_zeroed() {
        let value = empty();
        assert_eq!(i64::from(value.kind), AMF_VARIANT_EMPTY);
        assert_eq!(unsafe { value.value.raw }, [0, 0]);
        assert!(as_interface(&value).is_null());
    }
}
