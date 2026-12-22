// @ID@: a game window with raylib. Catch the falling squares with the
// paddle: left and right arrows (or A and D). Esc or the window's close
// button quits. CMake downloads and builds raylib the first time.
#include <string>
#include <vector>
#include "raylib.h"

constexpr int W = 800, H = 450;

struct Drop {
    float x, y, speed;
};

int main()
{
    InitWindow(W, H, "@ID@");
    SetTargetFPS(60);
    float paddle = W / 2.0f;
    std::vector<Drop> drops;
    int score = 0, missed = 0, frames = 0;
    while (!WindowShouldClose()) {
        if (IsKeyDown(KEY_LEFT) || IsKeyDown(KEY_A)) paddle -= 7;
        if (IsKeyDown(KEY_RIGHT) || IsKeyDown(KEY_D)) paddle += 7;
        paddle = paddle < 50 ? 50 : paddle > W - 50 ? W - 50 : paddle;
        if (++frames % 60 == 0) drops.push_back({static_cast<float>(GetRandomValue(20, W - 20)), 0, 2.0f + score * 0.2f});
        for (auto& d : drops) d.y += d.speed;
        // caught or missed: count it, then remove it (erase-remove)
        std::erase_if(drops, [&](const Drop& d) {
            if (d.y > H - 40 && d.y < H - 20 && d.x > paddle - 60 && d.x < paddle + 60) { ++score; return true; }
            if (d.y > H) { ++missed; return true; }
            return false;
        });
        BeginDrawing();
        ClearBackground(RAYWHITE);
        DrawRectangle(static_cast<int>(paddle) - 50, H - 30, 100, 12, DARKBLUE);
        for (const auto& d : drops) DrawRectangle(static_cast<int>(d.x) - 10, static_cast<int>(d.y) - 10, 20, 20, MAROON);
        DrawText(("Caught " + std::to_string(score) + "   Missed " + std::to_string(missed)).c_str(), 20, 20, 24, DARKGRAY);
        EndDrawing();
    }
    CloseWindow();
}
