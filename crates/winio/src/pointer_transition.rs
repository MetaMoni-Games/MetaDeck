#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerTransition {
    Update,
    Release,
    Cancel,
    Leave,
}
