pub fn get_trip_count(from: f64, to: f64, step: f64) -> i32 {
    let fromi = if (-32767.0..=32767.0).contains(&from) && f64::from(from as i32) == from {
        from as i32
    } else {
        i32::MIN
    };
    let toi = if (-32767.0..=32767.0).contains(&to) && f64::from(to as i32) == to {
        to as i32
    } else {
        i32::MIN
    };
    let stepi = if (-32767.0..=32767.0).contains(&step) && f64::from(step as i32) == step {
        step as i32
    } else {
        i32::MIN
    };

    if fromi == i32::MIN || toi == i32::MIN || stepi == i32::MIN || stepi == 0 {
        return -1;
    }

    if (stepi > 0 && toi < fromi) || (stepi < 0 && toi > fromi) {
        return 0;
    }

    toi.wrapping_sub(fromi)
        .checked_div(stepi)
        .map_or(-1, |q| q.saturating_add(1))
}
