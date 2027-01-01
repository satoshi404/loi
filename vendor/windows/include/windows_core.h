#ifndef LOI_WINDOWS_CORE_H
#define LOI_WINDOWS_CORE_H
#include <stdint.h>

typedef void* HANDLE;
typedef void* HWND;
typedef void* HINSTANCE;
typedef void* HMODULE;
typedef void* HICON;
typedef void* HCURSOR;
typedef void* HBRUSH;
typedef void* HMENU;
typedef void* HDC;
typedef void* LPVOID;
typedef const void* LPCVOID;
typedef unsigned long DWORD;
typedef unsigned int UINT;
typedef long LONG;
typedef int BOOL;
typedef unsigned short WORD;
typedef unsigned char BYTE;
typedef uintptr_t UINT_PTR;
typedef intptr_t LONG_PTR;
typedef UINT_PTR WPARAM;
typedef LONG_PTR LPARAM;
typedef LONG_PTR LRESULT;
typedef char* LPSTR;
typedef const char* LPCSTR;
typedef wchar_t* LPWSTR;
typedef const wchar_t* LPCWSTR;
typedef void* LPSECURITY_ATTRIBUTES;

#ifndef WINAPI
#define WINAPI __stdcall
#endif

typedef struct tagPOINT { LONG x; LONG y; } POINT;
typedef struct tagRECT { LONG left; LONG top; LONG right; LONG bottom; } RECT;
typedef struct tagMSG {
    HWND hwnd;
    UINT message;
    WPARAM wParam;
    LPARAM lParam;
    DWORD time;
    POINT pt;
    DWORD lPrivate;
} MSG;

typedef struct tagWNDCLASSEXA {
    UINT cbSize;
    UINT style;
    void* lpfnWndProc;
    int cbClsExtra;
    int cbWndExtra;
    HINSTANCE hInstance;
    HICON hIcon;
    HCURSOR hCursor;
    HBRUSH hbrBackground;
    LPCSTR lpszMenuName;
    LPCSTR lpszClassName;
    HICON hIconSm;
} WNDCLASSEXA;

#define CW_USEDEFAULT       0x80000000
#define WS_OVERLAPPED       0x00000000
#define WS_CAPTION          0x00C00000
#define WS_SYSMENU          0x00080000
#define WS_MINIMIZEBOX      0x00020000
#define WS_OVERLAPPEDWINDOW 0x00CF0000
#define WS_VISIBLE          0x10000000
#define WM_DESTROY          0x0002
#define WM_CLOSE            0x0010
#define WM_QUIT             0x0012
#define PM_REMOVE           0x0001
#define SW_SHOW             5
#define VK_ESCAPE           0x1B

WINAPI HMODULE GetModuleHandleA(LPCSTR lpModuleName);
WINAPI HCURSOR LoadCursorA(HINSTANCE hInstance, LPCSTR lpCursorName);
WINAPI HICON LoadIconA(HINSTANCE hInstance, LPCSTR lpIconName);
WINAPI WORD RegisterClassExA(const WNDCLASSEXA *lpWndClass);
WINAPI HWND CreateWindowExA(DWORD dwExStyle, LPCSTR lpClassName, LPCSTR lpWindowName,
    DWORD dwStyle, int X, int Y, int nWidth, int nHeight,
    HWND hWndParent, HMENU hMenu, HINSTANCE hInstance, LPVOID lpParam);
WINAPI BOOL ShowWindow(HWND hWnd, int nCmdShow);
WINAPI BOOL UpdateWindow(HWND hWnd);
WINAPI BOOL PeekMessageA(MSG *lpMsg, HWND hWnd, UINT wMsgFilterMin, UINT wMsgFilterMax, UINT wRemoveMsg);
WINAPI BOOL TranslateMessage(const MSG *lpMsg);
WINAPI LRESULT DispatchMessageA(const MSG *lpMsg);
WINAPI void PostQuitMessage(int nExitCode);
WINAPI LRESULT DefWindowProcA(HWND hWnd, UINT Msg, WPARAM wParam, LPARAM lParam);
WINAPI BOOL DestroyWindow(HWND hWnd);
WINAPI BOOL AdjustWindowRect(RECT *lpRect, DWORD dwStyle, BOOL bMenu);
WINAPI DWORD GetTickCount(void);
WINAPI void Sleep(DWORD dwMilliseconds);
WINAPI BOOL QueryPerformanceCounter(int64_t *lpPerformanceCount);
WINAPI BOOL QueryPerformanceFrequency(int64_t *lpFrequency);
WINAPI int GetSystemMetrics(int nIndex);
WINAPI BOOL GetClientRect(HWND hWnd, RECT *lpRect);
WINAPI HANDLE CreateEventA(LPSECURITY_ATTRIBUTES lpEventAttributes, BOOL bManualReset, BOOL bInitialState, LPCSTR lpName);
WINAPI BOOL CloseHandle(HANDLE hObject);
WINAPI DWORD WaitForSingleObject(HANDLE hHandle, DWORD dwMilliseconds);
WINAPI void OutputDebugStringA(LPCSTR lpOutputString);
WINAPI BOOL IsDebuggerPresent(void);

#endif
