/* @ID@: a game window with raylib. Catch the falling squares with the
   paddle: left and right arrows (or A and D). Esc or the window's close
   button quits. CMake downloads and builds raylib the first time. */
#include <stdio.h>
#include "raylib.h"

#define W 800
#define H 450

int main(void)
{
    InitWindow(W, H, "@ID@");
    SetTargetFPS(60);
    float paddle = W / 2.0f;
    Vector2 drop = {(float)GetRandomValue(20, W - 20), 0};
    float speed = 3.0f;
    int score = 0, missed = 0;
    while (!WindowShouldClose()) {
        if (IsKeyDown(KEY_LEFT) || IsKeyDown(KEY_A)) paddle -= 7;
        if (IsKeyDown(KEY_RIGHT) || IsKeyDown(KEY_D)) paddle += 7;
        if (paddle < 50) paddle = 50;
        if (paddle > W - 50) paddle = W - 50;
        drop.y += speed;
        if (drop.y > H - 40 && drop.y < H - 20 && drop.x > paddle - 60 && drop.x < paddle + 60) {
            score++;
            speed += 0.3f;
            drop = (Vector2){(float)GetRandomValue(20, W - 20), 0};
        } else if (drop.y > H) {
            missed++;
            drop = (Vector2){(float)GetRandomValue(20, W - 20), 0};
        }
        BeginDrawing();
        ClearBackground(RAYWHITE);
        DrawRectangle((int)paddle - 50, H - 30, 100, 12, DARKBLUE);
        DrawRectangle((int)drop.x - 10, (int)drop.y - 10, 20, 20, MAROON);
        char text[64];
        snprintf(text, sizeof text, "Caught %d   Missed %d", score, missed);
        DrawText(text, 20, 20, 24, DARKGRAY);
        EndDrawing();
    }
    CloseWindow();
    return 0;
}
