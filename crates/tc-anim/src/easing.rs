use tc_core::project::EasingKind;

pub fn eval_easing(kind: EasingKind, u: f64) -> f64 {
    let t = u.clamp(0.0, 1.0);
    match kind {
        EasingKind::Linear => t,
        EasingKind::EaseIn => t * t * t,
        EasingKind::EaseOut => {
            let inv = 1.0 - t;
            1.0 - inv * inv * inv
        }
        EasingKind::EaseInOut | EasingKind::SmoothFlyTo => {
            if t < 0.5 {
                4.0 * t * t * t
            } else {
                1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
            }
        }
        EasingKind::CubicBezier([x1, y1, x2, y2]) => solve_cubic_bezier(x1, y1, x2, y2, t),
    }
}

fn solve_cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, target_x: f64) -> f64 {
    if target_x <= 0.0 {
        return 0.0;
    }
    if target_x >= 1.0 {
        return 1.0;
    }
    let bez = |p1: f64, p2: f64, s: f64| -> f64 {
        let inv = 1.0 - s;
        3.0 * inv * inv * s * p1 + 3.0 * inv * s * s * p2 + s * s * s
    };
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for _ in 0..24 {
        let mid = 0.5 * (lo + hi);
        if bez(x1, x2, mid) < target_x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez(y1, y2, 0.5 * (lo + hi))
}
