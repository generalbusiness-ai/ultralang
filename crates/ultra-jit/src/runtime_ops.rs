use serde::{Deserialize, Serialize};
use thiserror::Error;
use ultra_ir::{BinOp, UnOp};

/// Runtime value for pure kernels (scalar, 1D vector, or 2D row-major matrix).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Scalar(i64),
    Vec1(Vec<i64>),
    Mat2 {
        rows: usize,
        cols: usize,
        data: Vec<i64>,
    },
}

impl Value {
    pub fn as_scalar(&self) -> Result<i64, EvalError> {
        match self {
            Self::Scalar(v) => Ok(*v),
            _ => Err(EvalError::ShapeMismatch("expected scalar".into())),
        }
    }

    pub fn as_vec1(&self) -> Result<&[i64], EvalError> {
        match self {
            Self::Vec1(v) => Ok(v),
            _ => Err(EvalError::ShapeMismatch("expected 1D array".into())),
        }
    }

    pub fn as_mat2(&self) -> Result<(usize, usize, &[i64]), EvalError> {
        match self {
            Self::Mat2 { rows, cols, data } => Ok((*rows, *cols, data)),
            _ => Err(EvalError::ShapeMismatch("expected 2D array".into())),
        }
    }

    /// Parses a JSON value (integer, 1D JSON array, or 2D nested JSON array) into `Value`.
    pub fn from_json(v: &serde_json::Value) -> Result<Self, EvalError> {
        if let Some(n) = v.as_i64() {
            return Ok(Self::Scalar(n));
        }
        if let Some(arr) = v.as_array() {
            if arr.is_empty() {
                return Ok(Self::Vec1(Vec::new()));
            }
            if arr[0].is_array() {
                let rows = arr.len();
                let cols = arr[0]
                    .as_array()
                    .ok_or_else(|| EvalError::ShapeMismatch("ragged 2D json".into()))?
                    .len();
                let mut data = Vec::with_capacity(rows * cols);
                for row in arr {
                    let r = row
                        .as_array()
                        .ok_or_else(|| EvalError::ShapeMismatch("ragged 2D json".into()))?;
                    if r.len() != cols {
                        return Err(EvalError::ShapeMismatch("ragged 2D rows".into()));
                    }
                    for elem in r {
                        data.push(
                            elem.as_i64()
                                .ok_or_else(|| EvalError::ShapeMismatch("non-int element".into()))?,
                        );
                    }
                }
                return Ok(Self::Mat2 { rows, cols, data });
            }
            let mut out = Vec::with_capacity(arr.len());
            for elem in arr {
                out.push(
                    elem.as_i64()
                        .ok_or_else(|| EvalError::ShapeMismatch("non-int element".into()))?,
                );
            }
            return Ok(Self::Vec1(out));
        }
        Err(EvalError::ShapeMismatch(
            "expected int, 1D array, or 2D array".into(),
        ))
    }

    /// Converts `Value` to JSON (2D matrices become nested JSON arrays).
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Scalar(v) => serde_json::Value::from(*v),
            Self::Vec1(v) => serde_json::Value::from(v.clone()),
            Self::Mat2 { rows, cols, data } => {
                let mut outer = Vec::with_capacity(*rows);
                for r in 0..*rows {
                    let slice = &data[r * cols..(r + 1) * cols];
                    outer.push(serde_json::Value::from(slice.to_vec()));
                }
                serde_json::Value::Array(outer)
            }
        }
    }
}

#[derive(Debug, Error)]
pub enum EvalError {
    #[error("shape mismatch: {0}")]
    ShapeMismatch(String),
    #[error("unknown function `{0}`")]
    UnknownFn(String),
    #[error("jit error: {0}")]
    Jit(String),
}

#[inline(always)]
pub fn eval_scalar_bin(op: BinOp, a: i64, b: i64) -> i64 {
    match op {
        BinOp::Add => a.wrapping_add(b),
        BinOp::Sub => a.wrapping_sub(b),
        BinOp::Mul => a.wrapping_mul(b),
        BinOp::Div | BinOp::Divz => {
            if b == 0 {
                0
            } else {
                a.wrapping_div(b)
            }
        }
        BinOp::Rem => {
            if b == 0 {
                0
            } else {
                a.wrapping_rem(b)
            }
        }
        BinOp::Mod => {
            if b == 0 {
                0
            } else {
                a.rem_euclid(b)
            }
        }
        BinOp::Min => a.min(b),
        BinOp::Max => a.max(b),
        BinOp::Eq => i64::from(a == b),
        BinOp::Ne => i64::from(a != b),
        BinOp::Lt => i64::from(a < b),
        BinOp::Le => i64::from(a <= b),
        BinOp::Gt => i64::from(a > b),
        BinOp::Ge => i64::from(a >= b),
        BinOp::And => a & b,
        BinOp::Or => a | b,
        BinOp::Xor => a ^ b,
        BinOp::Shl => a.wrapping_shl((b & 63) as u32),
        BinOp::Shr => a.wrapping_shr((b & 63) as u32),
        BinOp::Ushr => ((a as u64).wrapping_shr((b & 63) as u32)) as i64,
        BinOp::Ult => i64::from((a as u64) < (b as u64)),
        BinOp::Ule => i64::from((a as u64) <= (b as u64)),
        BinOp::Ugt => i64::from((a as u64) > (b as u64)),
        BinOp::Uge => i64::from((a as u64) >= (b as u64)),
    }
}

#[inline(always)]
pub fn eval_scalar_un(op: UnOp, a: i64) -> i64 {
    match op {
        UnOp::Neg => a.wrapping_neg(),
        UnOp::Abs => a.wrapping_abs(),
        UnOp::Not => i64::from(a == 0),
    }
}

pub fn broadcast_bin(op: BinOp, a: &Value, b: &Value) -> Result<Value, EvalError> {
    match (a, b) {
        (Value::Scalar(x), Value::Scalar(y)) => Ok(Value::Scalar(eval_scalar_bin(op, *x, *y))),
        (Value::Vec1(xs), Value::Scalar(y)) => Ok(Value::Vec1(
            xs.iter().map(|&x| eval_scalar_bin(op, x, *y)).collect(),
        )),
        (Value::Scalar(x), Value::Vec1(ys)) => Ok(Value::Vec1(
            ys.iter().map(|&y| eval_scalar_bin(op, *x, y)).collect(),
        )),
        (Value::Vec1(xs), Value::Vec1(ys)) => {
            if xs.len() != ys.len() {
                return Err(EvalError::ShapeMismatch(format!(
                    "1D length mismatch: {} vs {}",
                    xs.len(),
                    ys.len()
                )));
            }
            Ok(Value::Vec1(
                xs.iter()
                    .zip(ys.iter())
                    .map(|(&x, &y)| eval_scalar_bin(op, x, y))
                    .collect(),
            ))
        }
        (Value::Mat2 { rows, cols, data }, Value::Scalar(y)) => Ok(Value::Mat2 {
            rows: *rows,
            cols: *cols,
            data: data.iter().map(|&x| eval_scalar_bin(op, x, *y)).collect(),
        }),
        (Value::Scalar(x), Value::Mat2 { rows, cols, data }) => Ok(Value::Mat2 {
            rows: *rows,
            cols: *cols,
            data: data.iter().map(|&y| eval_scalar_bin(op, *x, y)).collect(),
        }),
        (
            Value::Mat2 {
                rows: r1,
                cols: c1,
                data: d1,
            },
            Value::Mat2 {
                rows: r2,
                cols: c2,
                data: d2,
            },
        ) => {
            if r1 != r2 || c1 != c2 {
                return Err(EvalError::ShapeMismatch(format!(
                    "2D shape mismatch: [{r1},{c1}] vs [{r2},{c2}]"
                )));
            }
            Ok(Value::Mat2 {
                rows: *r1,
                cols: *c1,
                data: d1
                    .iter()
                    .zip(d2.iter())
                    .map(|(&x, &y)| eval_scalar_bin(op, x, y))
                    .collect(),
            })
        }
        _ => Err(EvalError::ShapeMismatch(
            "cannot broadcast 1D and 2D arrays directly".into(),
        )),
    }
}

pub fn broadcast_un(op: UnOp, a: &Value) -> Value {
    match a {
        Value::Scalar(x) => Value::Scalar(eval_scalar_un(op, *x)),
        Value::Vec1(xs) => Value::Vec1(xs.iter().map(|&x| eval_scalar_un(op, x)).collect()),
        Value::Mat2 { rows, cols, data } => Value::Mat2 {
            rows: *rows,
            cols: *cols,
            data: data.iter().map(|&x| eval_scalar_un(op, x)).collect(),
        },
    }
}

pub fn broadcast_sel(c: &Value, t: &Value, f: &Value) -> Result<Value, EvalError> {
    // Determine target shape from the highest-rank operand.
    if let Some((rows, cols)) = [c, t, f].iter().find_map(|v| match v {
        Value::Mat2 { rows, cols, .. } => Some((*rows, *cols)),
        _ => None,
    }) {
        let n = rows * cols;
        let get = |v: &Value, i: usize| -> Result<i64, EvalError> {
            match v {
                Value::Scalar(x) => Ok(*x),
                Value::Mat2 {
                    rows: r,
                    cols: c2,
                    data,
                } if *r == rows && *c2 == cols => Ok(data[i]),
                _ => Err(EvalError::ShapeMismatch("sel 2D shape mismatch".into())),
            }
        };
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            out.push(if get(c, i)? != 0 {
                get(t, i)?
            } else {
                get(f, i)?
            });
        }
        return Ok(Value::Mat2 {
            rows,
            cols,
            data: out,
        });
    }
    if let Some(len) = [c, t, f].iter().find_map(|v| match v {
        Value::Vec1(xs) => Some(xs.len()),
        _ => None,
    }) {
        let get = |v: &Value, i: usize| -> Result<i64, EvalError> {
            match v {
                Value::Scalar(x) => Ok(*x),
                Value::Vec1(xs) if xs.len() == len => Ok(xs[i]),
                _ => Err(EvalError::ShapeMismatch("sel 1D length mismatch".into())),
            }
        };
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            out.push(if get(c, i)? != 0 {
                get(t, i)?
            } else {
                get(f, i)?
            });
        }
        return Ok(Value::Vec1(out));
    }
    let cv = c.as_scalar()?;
    Ok(Value::Scalar(if cv != 0 {
        t.as_scalar()?
    } else {
        f.as_scalar()?
    }))
}

pub fn shift1(xs: &[i64], delta: i64, fill: i64) -> Vec<i64> {
    let n = xs.len() as i64;
    let mut out = vec![fill; xs.len()];
    for (i, slot) in out.iter_mut().enumerate() {
        let src = (i as i64) - delta;
        if src >= 0 && src < n {
            *slot = xs[src as usize];
        }
    }
    out
}

pub fn shift2(rows: usize, cols: usize, data: &[i64], dr: i64, dc: i64, fill: i64) -> Vec<i64> {
    let mut out = vec![fill; rows * cols];
    for r in 0..rows {
        let sr = (r as i64) - dr;
        if sr < 0 || sr >= rows as i64 {
            continue;
        }
        let sr = sr as usize;
        for c in 0..cols {
            let sc = (c as i64) - dc;
            if sc >= 0 && sc < cols as i64 {
                out[r * cols + c] = data[sr * cols + sc as usize];
            }
        }
    }
    out
}

/// Centered zero-padded 1D sliding window sum of width `width`.
pub fn win_sum1(width: usize, xs: &[i64]) -> Vec<i64> {
    let n = xs.len();
    let half = (width / 2) as isize;
    let mut out = vec![0i64; n];
    for (i, slot) in out.iter_mut().enumerate() {
        let mut acc = 0i64;
        for k in 0..width {
            let idx = (i as isize) + (k as isize) - half;
            if idx >= 0 && (idx as usize) < n {
                acc = acc.wrapping_add(xs[idx as usize]);
            }
        }
        *slot = acc;
    }
    out
}

/// Centered zero-padded 2D sliding window sum of size `kh x kw` (e.g. 3x3 Moore neighborhood).
pub fn win_sum2(kh: usize, kw: usize, rows: usize, cols: usize, data: &[i64]) -> Vec<i64> {
    let hh = (kh / 2) as isize;
    let hw = (kw / 2) as isize;
    let mut out = vec![0i64; rows * cols];
    for r in 0..rows {
        for c in 0..cols {
            let mut acc = 0i64;
            for dr in 0..kh {
                let nr = (r as isize) + (dr as isize) - hh;
                if nr < 0 || (nr as usize) >= rows {
                    continue;
                }
                let row_off = (nr as usize) * cols;
                for dc in 0..kw {
                    let nc = (c as isize) + (dc as isize) - hw;
                    if nc >= 0 && (nc as usize) < cols {
                        acc = acc.wrapping_add(data[row_off + nc as usize]);
                    }
                }
            }
            out[r * cols + c] = acc;
        }
    }
    out
}

pub fn matmul(
    m: usize,
    k: usize,
    a: &[i64],
    k2: usize,
    n: usize,
    b: &[i64],
) -> Result<Value, EvalError> {
    if k != k2 {
        return Err(EvalError::ShapeMismatch(format!(
            "matmul inner dim mismatch: {k} vs {k2}"
        )));
    }
    let mut out = vec![0i64; m * n];
    for i in 0..m {
        for kk in 0..k {
            let aik = a[i * k + kk];
            let b_row = &b[kk * n..(kk + 1) * n];
            let c_row = &mut out[i * n..(i + 1) * n];
            for j in 0..n {
                c_row[j] = c_row[j].wrapping_add(aik.wrapping_mul(b_row[j]));
            }
        }
    }
    Ok(Value::Mat2 {
        rows: m,
        cols: n,
        data: out,
    })
}
