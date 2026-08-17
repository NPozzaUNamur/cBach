// Primitive string form
pub const TELL: &str = "tell";
pub const ASK: &str = "ask";
pub const GET: &str = "get";
pub const NASK: &str = "nask";

// Primitive opening string form
pub const TELL_OPEN: &str = "tell(";
pub const ASK_OPEN: &str = "ask(";
pub const GET_OPEN: &str = "get(";
pub const NASK_OPEN: &str = "nask(";

// Location (target blackboard) prefix
pub const AT: &str = "@";

// Wait time agent
pub const WAIT_OPEN: &str = "wait(";

// Timing suffix delimiters
pub const TIME_OPEN: &str = "{";
pub const TIME_CLOSE: &str = "}";

// Multiplicity suffix delimiters
pub const MULT_OPEN: &str = "[";
pub const MULT_CLOSE: &str = "]";

// Duration units and their value in milliseconds (the base unit).
pub const UNITS: [(&str, u64); 4] =
    [("ms", 1), ("s", 1_000), ("m", 60_000), ("h", 3_600_000)];

// Operation string form
pub const CHOICE: &str = "+";
pub const PARALLELE: &str = "||";
pub const SEQUENCE: &str = ";";