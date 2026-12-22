//! @PACKAGE@: a game window with macroquad. Catch the falling squares with the
//! paddle: left and right arrows (or A and D). Esc quits. Cargo downloads
//! and builds macroquad the first time (that needs the internet).
use macroquad::prelude::*;

struct Drop {
    x: f32,
    y: f32,
    speed: f32,
}

#[macroquad::main("@PACKAGE@")]
async fn main() {
    let mut paddle = screen_width() / 2.0;
    let mut drops: Vec<Drop> = Vec::new();
    let (mut score, mut missed, mut timer) = (0, 0, 0.0);
    loop {
        if is_key_pressed(KeyCode::Escape) {
            break;
        }
        let (w, h) = (screen_width(), screen_height());
        if is_key_down(KeyCode::Left) || is_key_down(KeyCode::A) {
            paddle -= 420.0 * get_frame_time();
        }
        if is_key_down(KeyCode::Right) || is_key_down(KeyCode::D) {
            paddle += 420.0 * get_frame_time();
        }
        paddle = paddle.clamp(50.0, w - 50.0);
        timer += get_frame_time();
        if timer > 1.0 {
            timer = 0.0;
            drops.push(Drop { x: rand::gen_range(20.0, w - 20.0), y: 0.0, speed: 120.0 + score as f32 * 12.0 });
        }
        for d in &mut drops {
            d.y += d.speed * get_frame_time();
        }
        drops.retain(|d| {
            if d.y > h - 40.0 && d.y < h - 20.0 && (d.x - paddle).abs() < 60.0 {
                score += 1;
                false
            } else if d.y > h {
                missed += 1;
                false
            } else {
                true
            }
        });
        clear_background(WHITE);
        draw_rectangle(paddle - 50.0, h - 30.0, 100.0, 12.0, DARKBLUE);
        for d in &drops {
            draw_rectangle(d.x - 10.0, d.y - 10.0, 20.0, 20.0, MAROON);
        }
        draw_text(&format!("Caught {score}   Missed {missed}"), 20.0, 40.0, 30.0, DARKGRAY);
        next_frame().await;
    }
}
