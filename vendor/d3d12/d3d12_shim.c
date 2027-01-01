#include <stdint.h>
#include <windows.h>
#include <d3d12.h>
#include <dxgi1_4.h>
#include <d3dcompiler.h>
#include <math.h>
#include <string.h>

#pragma comment(lib, "d3d12.lib")
#pragma comment(lib, "dxgi.lib")
#pragma comment(lib, "d3dcompiler.lib")

static inline HRESULT hr_of(int32_t v) { return (HRESULT)v; }

int32_t loi_d3d12_enable_debug_layer(void) {
#ifdef _DEBUG
    ID3D12Debug* dbg = NULL;
    if (SUCCEEDED(D3D12GetDebugInterface(&IID_ID3D12Debug, (void**)&dbg))) {
        dbg->lpVtbl->EnableDebugLayer(dbg);
        dbg->lpVtbl->Release(dbg);
        return 0;
    }
    return -1;
#else
    return 0;
#endif
}

int32_t loi_dxgi_create_factory(uint32_t flags, uint64_t* out_factory) {
    IDXGIFactory4* factory = NULL;
    HRESULT hr = CreateDXGIFactory2(flags, &IID_IDXGIFactory4, (void**)&factory);
    if (FAILED(hr)) return (int32_t)hr;
    *out_factory = (uint64_t)(uintptr_t)factory;
    return 0;
}

int32_t loi_d3d12_create_device(uint64_t adapter, uint32_t min_feature_level, uint64_t* out_device) {
    ID3D12Device* device = NULL;
    HRESULT hr = D3D12CreateDevice((IUnknown*)(uintptr_t)adapter, (D3D_FEATURE_LEVEL)min_feature_level, &IID_ID3D12Device, (void**)&device);
    if (FAILED(hr)) return (int32_t)hr;
    *out_device = (uint64_t)(uintptr_t)device;
    return 0;
}

int32_t loi_d3d12_create_command_queue(uint64_t device_h, int32_t type, int32_t priority, uint32_t flags, uint64_t* out_queue) {
    ID3D12Device* device = (ID3D12Device*)(uintptr_t)device_h;
    D3D12_COMMAND_QUEUE_DESC desc;
    desc.Type = (D3D12_COMMAND_LIST_TYPE)type;
    desc.Priority = priority;
    desc.Flags = (D3D12_COMMAND_QUEUE_FLAGS)flags;
    desc.NodeMask = 0;
    ID3D12CommandQueue* q = NULL;
    HRESULT hr = device->lpVtbl->CreateCommandQueue(device, &desc, &IID_ID3D12CommandQueue, (void**)&q);
    if (FAILED(hr)) return (int32_t)hr;
    *out_queue = (uint64_t)(uintptr_t)q;
    return 0;
}

int32_t loi_dxgi_factory_create_swapchain(uint64_t factory_h, uint64_t queue_h, uint64_t hwnd, uint32_t width, uint32_t height, uint32_t buffer_count, uint64_t* out_swapchain) {
    IDXGIFactory4* factory = (IDXGIFactory4*)(uintptr_t)factory_h;
    ID3D12CommandQueue* queue = (ID3D12CommandQueue*)(uintptr_t)queue_h;
    DXGI_SWAP_CHAIN_DESC1 desc;
    ZeroMemory(&desc, sizeof(desc));
    desc.Width = width;
    desc.Height = height;
    desc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    desc.SampleDesc.Count = 1;
    desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    desc.BufferCount = buffer_count;
    desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
    IDXGISwapChain1* sc1 = NULL;
    HRESULT hr = factory->lpVtbl->CreateSwapChainForHwnd(factory, (IUnknown*)queue, (HWND)(uintptr_t)hwnd, &desc, NULL, NULL, &sc1);
    if (FAILED(hr)) return (int32_t)hr;
    IDXGISwapChain3* sc3 = NULL;
    hr = sc1->lpVtbl->QueryInterface(sc1, &IID_IDXGISwapChain3, (void**)&sc3);
    sc1->lpVtbl->Release(sc1);
    if (FAILED(hr)) return (int32_t)hr;
    *out_swapchain = (uint64_t)(uintptr_t)sc3;
    return 0;
}

int32_t loi_d3d12_create_command_allocator(uint64_t device_h, int32_t type, uint64_t* out_alloc) {
    ID3D12Device* device = (ID3D12Device*)(uintptr_t)device_h;
    ID3D12CommandAllocator* a = NULL;
    HRESULT hr = device->lpVtbl->CreateCommandAllocator(device, (D3D12_COMMAND_LIST_TYPE)type, &IID_ID3D12CommandAllocator, (void**)&a);
    if (FAILED(hr)) return (int32_t)hr;
    *out_alloc = (uint64_t)(uintptr_t)a;
    return 0;
}

int32_t loi_d3d12_create_command_list(uint64_t device_h, uint64_t alloc_h, uint64_t* out_list) {
    ID3D12Device* device = (ID3D12Device*)(uintptr_t)device_h;
    ID3D12CommandAllocator* alloc = (ID3D12CommandAllocator*)(uintptr_t)alloc_h;
    ID3D12GraphicsCommandList* list = NULL;
    HRESULT hr = device->lpVtbl->CreateCommandList(device, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, alloc, NULL, &IID_ID3D12GraphicsCommandList, (void**)&list);
    if (FAILED(hr)) return (int32_t)hr;
    list->lpVtbl->Close(list);
    *out_list = (uint64_t)(uintptr_t)list;
    return 0;
}

int32_t loi_d3d12_create_rtv_heap(uint64_t device_h, uint32_t count, uint64_t* out_heap) {
    ID3D12Device* device = (ID3D12Device*)(uintptr_t)device_h;
    D3D12_DESCRIPTOR_HEAP_DESC desc;
    desc.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV;
    desc.NumDescriptors = count;
    desc.Flags = D3D12_DESCRIPTOR_HEAP_FLAG_NONE;
    desc.NodeMask = 0;
    ID3D12DescriptorHeap* heap = NULL;
    HRESULT hr = device->lpVtbl->CreateDescriptorHeap(device, &desc, &IID_ID3D12DescriptorHeap, (void**)&heap);
    if (FAILED(hr)) return (int32_t)hr;
    *out_heap = (uint64_t)(uintptr_t)heap;
    return 0;
}

uint32_t loi_d3d12_rtv_descriptor_size(uint64_t device_h) {
    ID3D12Device* device = (ID3D12Device*)(uintptr_t)device_h;
    return device->lpVtbl->GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
}

int32_t loi_d3d12_create_rtv(uint64_t device_h, uint64_t swapchain_h, uint32_t buffer_index, uint64_t rtv_heap_h, uint32_t rtv_descriptor_size) {
    ID3D12Device* device = (ID3D12Device*)(uintptr_t)device_h;
    IDXGISwapChain3* sc = (IDXGISwapChain3*)(uintptr_t)swapchain_h;
    ID3D12DescriptorHeap* heap = (ID3D12DescriptorHeap*)(uintptr_t)rtv_heap_h;
    ID3D12Resource* buf = NULL;
    HRESULT hr = sc->lpVtbl->GetBuffer(sc, buffer_index, &IID_ID3D12Resource, (void**)&buf);
    if (FAILED(hr)) return (int32_t)hr;
    D3D12_CPU_DESCRIPTOR_HANDLE handle;
    heap->lpVtbl->GetCPUDescriptorHandleForHeapStart(heap, &handle);
    handle.ptr += (SIZE_T)buffer_index * (SIZE_T)rtv_descriptor_size;
    device->lpVtbl->CreateRenderTargetView(device, buf, NULL, handle);
    buf->lpVtbl->Release(buf);
    return 0;
}

int32_t loi_d3d12_create_fence(uint64_t device_h, uint64_t initial, uint64_t* out_fence) {
    ID3D12Device* device = (ID3D12Device*)(uintptr_t)device_h;
    ID3D12Fence* f = NULL;
    HRESULT hr = device->lpVtbl->CreateFence(device, initial, D3D12_FENCE_FLAG_NONE, &IID_ID3D12Fence, (void**)&f);
    if (FAILED(hr)) return (int32_t)hr;
    *out_fence = (uint64_t)(uintptr_t)f;
    return 0;
}
uint64_t loi_d3d12_fence_value(uint64_t fence_h) {
    ID3D12Fence* f = (ID3D12Fence*)(uintptr_t)fence_h;
    return f->lpVtbl->GetCompletedValue(f);
}
int32_t loi_d3d12_fence_signal(uint64_t queue_h, uint64_t fence_h, uint64_t value) {
    ID3D12CommandQueue* q = (ID3D12CommandQueue*)(uintptr_t)queue_h;
    ID3D12Fence* f = (ID3D12Fence*)(uintptr_t)fence_h;
    return (int32_t)q->lpVtbl->Signal(q, f, value);
}
int32_t loi_d3d12_fence_wait(uint64_t fence_h, uint64_t value) {
    ID3D12Fence* f = (ID3D12Fence*)(uintptr_t)fence_h;
    if (f->lpVtbl->GetCompletedValue(f) >= value) return 0;
    HANDLE ev = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!ev) return -1;
    HRESULT hr = f->lpVtbl->SetEventOnCompletion(f, value, ev);
    if (FAILED(hr)) { CloseHandle(ev); return (int32_t)hr; }
    WaitForSingleObject(ev, INFINITE);
    CloseHandle(ev);
    return 0;
}
int32_t loi_d3d12_command_allocator_reset(uint64_t alloc_h) {
    ID3D12CommandAllocator* a = (ID3D12CommandAllocator*)(uintptr_t)alloc_h;
    return (int32_t)a->lpVtbl->Reset(a);
}
int32_t loi_d3d12_command_list_reset(uint64_t list_h, uint64_t alloc_h) {
    ID3D12GraphicsCommandList* l = (ID3D12GraphicsCommandList*)(uintptr_t)list_h;
    ID3D12CommandAllocator* a = (ID3D12CommandAllocator*)(uintptr_t)alloc_h;
    return (int32_t)l->lpVtbl->Reset(l, a, NULL);
}
int32_t loi_d3d12_command_list_close(uint64_t list_h) {
    ID3D12GraphicsCommandList* l = (ID3D12GraphicsCommandList*)(uintptr_t)list_h;
    return (int32_t)l->lpVtbl->Close(l);
}

static void transition(ID3D12GraphicsCommandList* l, ID3D12Resource* res, D3D12_RESOURCE_STATES before, D3D12_RESOURCE_STATES after) {
    D3D12_RESOURCE_BARRIER b;
    ZeroMemory(&b, sizeof(b));
    b.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION;
    b.Transition.pResource = res;
    b.Transition.StateBefore = before;
    b.Transition.StateAfter = after;
    b.Transition.Subresource = D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES;
    l->lpVtbl->ResourceBarrier(l, 1, &b);
}

int32_t loi_d3d12_command_list_resource_barrier_present_to_rt(uint64_t list_h, uint64_t swapchain_h, uint32_t buffer_index) {
    ID3D12GraphicsCommandList* l = (ID3D12GraphicsCommandList*)(uintptr_t)list_h;
    IDXGISwapChain3* sc = (IDXGISwapChain3*)(uintptr_t)swapchain_h;
    ID3D12Resource* buf = NULL;
    HRESULT hr = sc->lpVtbl->GetBuffer(sc, buffer_index, &IID_ID3D12Resource, (void**)&buf);
    if (FAILED(hr)) return (int32_t)hr;
    transition(l, buf, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
    buf->lpVtbl->Release(buf);
    return 0;
}
int32_t loi_d3d12_command_list_resource_barrier_rt_to_present(uint64_t list_h, uint64_t swapchain_h, uint32_t buffer_index) {
    ID3D12GraphicsCommandList* l = (ID3D12GraphicsCommandList*)(uintptr_t)list_h;
    IDXGISwapChain3* sc = (IDXGISwapChain3*)(uintptr_t)swapchain_h;
    ID3D12Resource* buf = NULL;
    HRESULT hr = sc->lpVtbl->GetBuffer(sc, buffer_index, &IID_ID3D12Resource, (void**)&buf);
    if (FAILED(hr)) return (int32_t)hr;
    transition(l, buf, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_PRESENT);
    buf->lpVtbl->Release(buf);
    return 0;
}
int32_t loi_d3d12_command_list_clear_rtv(uint64_t list_h, uint64_t rtv_heap_h, uint32_t rtv_descriptor_size, uint32_t buffer_index, float r, float g, float b, float a) {
    ID3D12GraphicsCommandList* l = (ID3D12GraphicsCommandList*)(uintptr_t)list_h;
    ID3D12DescriptorHeap* heap = (ID3D12DescriptorHeap*)(uintptr_t)rtv_heap_h;
    D3D12_CPU_DESCRIPTOR_HANDLE handle;
    heap->lpVtbl->GetCPUDescriptorHandleForHeapStart(heap, &handle);
    handle.ptr += (SIZE_T)buffer_index * (SIZE_T)rtv_descriptor_size;
    float color[4] = { r, g, b, a };
    l->lpVtbl->ClearRenderTargetView(l, handle, color, 0, NULL);
    return 0;
}
int32_t loi_d3d12_execute_command_list(uint64_t queue_h, uint64_t list_h) {
    ID3D12CommandQueue* q = (ID3D12CommandQueue*)(uintptr_t)queue_h;
    ID3D12CommandList* lists[1];
    lists[0] = (ID3D12CommandList*)(uintptr_t)list_h;
    q->lpVtbl->ExecuteCommandLists(q, 1, lists);
    return 0;
}
int32_t loi_dxgi_swapchain_present(uint64_t swapchain_h, uint32_t sync_interval, uint32_t flags) {
    IDXGISwapChain3* sc = (IDXGISwapChain3*)(uintptr_t)swapchain_h;
    return (int32_t)sc->lpVtbl->Present(sc, sync_interval, flags);
}
uint32_t loi_dxgi_swapchain_current_backbuffer(uint64_t swapchain_h) {
    IDXGISwapChain3* sc = (IDXGISwapChain3*)(uintptr_t)swapchain_h;
    return sc->lpVtbl->GetCurrentBackBufferIndex(sc);
}
void loi_d3d12_release(uint64_t handle) {
    IUnknown* o = (IUnknown*)(uintptr_t)handle;
    if (o) o->lpVtbl->Release(o);
}
void loi_dxgi_release(uint64_t handle) {
    IUnknown* o = (IUnknown*)(uintptr_t)handle;
    if (o) o->lpVtbl->Release(o);
}
