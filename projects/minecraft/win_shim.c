#include <stdint.h>
#include <windows.h>

static LRESULT CALLBACK loi_wndproc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_DESTROY || msg == WM_CLOSE) { PostQuitMessage(0); return 0; }
    if (msg == WM_SETCURSOR) {
        SetCursor(NULL);
        return 1;
    }
    return DefWindowProcA(hwnd, msg, wp, lp);
}

uint64_t loi_win_create(int32_t width, int32_t height) {
    HINSTANCE inst = GetModuleHandleA(NULL);
    WNDCLASSEXA wc;
    ZeroMemory(&wc, sizeof(wc));
    wc.cbSize = sizeof(wc);
    wc.style = CS_HREDRAW | CS_VREDRAW;
    wc.lpfnWndProc = loi_wndproc;
    wc.hInstance = inst;
    wc.hCursor = LoadCursorA(NULL, (LPCSTR)32512);
    wc.lpszClassName = "LoiMinecraft";
    RegisterClassExA(&wc);
    RECT r = {0,0,width,height};
    AdjustWindowRect(&r, WS_OVERLAPPEDWINDOW, FALSE);
    HWND hwnd = CreateWindowExA(0, "LoiMinecraft", "Loi Minecraft (D3D12)", WS_OVERLAPPEDWINDOW,
        CW_USEDEFAULT, CW_USEDEFAULT, r.right-r.left, r.bottom-r.top,
        NULL, NULL, inst, NULL);
    if (hwnd) {
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        ShowCursor(FALSE);
    }
    return (uint64_t)(uintptr_t)hwnd;
}

int32_t loi_win_pump(void) {
    MSG msg;
    while (PeekMessageA(&msg, NULL, 0, 0, PM_REMOVE)) {
        if (msg.message == WM_QUIT) return 0;
        TranslateMessage(&msg);
        DispatchMessageA(&msg);
    }
    return 1;
}

void loi_win_sleep(uint32_t ms) { Sleep(ms); }

int32_t loi_win_key_down(int32_t vk) {
    return (GetAsyncKeyState(vk) & 0x8000) != 0 ? 1 : 0;
}

void loi_win_get_mouse_delta(int32_t* dx, int32_t* dy) {
    POINT p;
    GetCursorPos(&p);
    RECT rc;
    GetClientRect(GetForegroundWindow(), &rc);
    POINT center = { (rc.right - rc.left) / 2, (rc.bottom - rc.top) / 2 };
    ClientToScreen(GetForegroundWindow(), &center);
    *dx = p.x - center.x;
    *dy = p.y - center.y;
    SetCursorPos(center.x, center.y);
}

void loi_win_center_cursor(void) {
    HWND hwnd = GetForegroundWindow();
    RECT rc;
    GetClientRect(hwnd, &rc);
    POINT center = { (rc.right - rc.left) / 2, (rc.bottom - rc.top) / 2 };
    ClientToScreen(hwnd, &center);
    SetCursorPos(center.x, center.y);
}

double loi_win_time_seconds(void) {
    static LARGE_INTEGER freq;
    static int init = 0;
    LARGE_INTEGER now;
    if (!init) { QueryPerformanceFrequency(&freq); init = 1; }
    QueryPerformanceCounter(&now);
    return (double)now.QuadPart / (double)freq.QuadPart;
}
