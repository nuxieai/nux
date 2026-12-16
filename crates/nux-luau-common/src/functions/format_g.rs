use alloc::format;
use alloc::string::String;

pub fn format_g(v: f64, precision: i32) -> String {
    let precision = precision.max(1);

    if v == 0.0 {
        return if v.is_sign_negative() {
            String::from("-0")
        } else {
            String::from("0")
        };
    }

    if v.is_nan() {
        return String::from("nan");
    }
    if v.is_infinite() {
        return String::from(if v < 0.0 { "-inf" } else { "inf" });
    }

    // `{:.*e}` yields `d.dddde SXX`; recover the decimal exponent.
    let prec_minus_one = precision.saturating_sub(1);
    let sci = format!("{:.*e}", prec_minus_one as usize, v);
    let (mant, exp_part) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let exp: i32 = exp_part.parse().unwrap_or(0);

    if exp >= -4 && exp < precision {
        let frac = prec_minus_one.saturating_sub(exp).max(0) as usize;
        let mut s = format!("{:.*}", frac, v);
        if s.contains('.') {
            while s.ends_with('0') {
                s.pop();
            }
            if s.ends_with('.') {
                s.pop();
            }
        }
        s
    } else {
        let mut m = String::from(mant);
        if m.contains('.') {
            while m.ends_with('0') {
                m.pop();
            }
            if m.ends_with('.') {
                m.pop();
            }
        }
        format!(
            "{}e{}{:02}",
            m,
            if exp < 0 { "-" } else { "+" },
            exp.unsigned_abs()
        )
    }
}
