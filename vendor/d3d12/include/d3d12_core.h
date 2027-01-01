#ifndef LOI_D3D12_CORE_H
#define LOI_D3D12_CORE_H
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Handles are passed as uint64_t (pointer-sized). Out handles are -> u64 in Loi. */
int32_t loi_d3d12_enable_debug_layer(void);
int32_t loi_dxgi_create_factory(uint32_t flags, uint64_t* out_factory);
int32_t loi_d3d12_create_device(uint64_t adapter, uint32_t min_feature_level, uint64_t* out_device);
int32_t loi_d3d12_create_command_queue(uint64_t device, int32_t type, int32_t priority, uint32_t flags, uint64_t* out_queue);
int32_t loi_dxgi_factory_create_swapchain(uint64_t factory, uint64_t queue, uint64_t hwnd, uint32_t width, uint32_t height, uint32_t buffer_count, uint64_t* out_swapchain);
int32_t loi_d3d12_create_command_allocator(uint64_t device, int32_t type, uint64_t* out_alloc);
int32_t loi_d3d12_create_command_list(uint64_t device, uint64_t alloc, uint64_t* out_list);
int32_t loi_d3d12_create_rtv_heap(uint64_t device, uint32_t count, uint64_t* out_heap);
uint32_t loi_d3d12_rtv_descriptor_size(uint64_t device);
int32_t loi_d3d12_create_rtv(uint64_t device, uint64_t swapchain, uint32_t buffer_index, uint64_t rtv_heap, uint32_t rtv_descriptor_size);
int32_t loi_d3d12_create_fence(uint64_t device, uint64_t initial, uint64_t* out_fence);
uint64_t loi_d3d12_fence_value(uint64_t fence);
int32_t loi_d3d12_fence_signal(uint64_t queue, uint64_t fence, uint64_t value);
int32_t loi_d3d12_fence_wait(uint64_t fence, uint64_t value);
int32_t loi_d3d12_command_allocator_reset(uint64_t alloc);
int32_t loi_d3d12_command_list_reset(uint64_t list, uint64_t alloc);
int32_t loi_d3d12_command_list_close(uint64_t list);
int32_t loi_d3d12_command_list_clear_rtv(uint64_t list, uint64_t rtv_heap, uint32_t rtv_descriptor_size, uint32_t buffer_index, float r, float g, float b, float a);
int32_t loi_d3d12_command_list_resource_barrier_present_to_rt(uint64_t list, uint64_t swapchain, uint32_t buffer_index);
int32_t loi_d3d12_command_list_resource_barrier_rt_to_present(uint64_t list, uint64_t swapchain, uint32_t buffer_index);
int32_t loi_d3d12_execute_command_list(uint64_t queue, uint64_t list);
int32_t loi_dxgi_swapchain_present(uint64_t swapchain, uint32_t sync_interval, uint32_t flags);
uint32_t loi_dxgi_swapchain_current_backbuffer(uint64_t swapchain);
void loi_d3d12_release(uint64_t handle);
void loi_dxgi_release(uint64_t handle);

/* Simple voxel renderer (flat-color cubes via one dynamic vertex buffer). */
int32_t loi_d3d12_renderer_init(uint64_t device, uint64_t cmd_list, uint32_t width, uint32_t height);
int32_t loi_d3d12_renderer_set_camera(float px, float py, float pz, float yaw, float pitch, float fov_deg);
int32_t loi_d3d12_renderer_begin(uint64_t list, uint64_t rtv_heap, uint32_t rtv_descriptor_size, uint32_t buffer_index, float r, float g, float b, float a);
int32_t loi_d3d12_renderer_draw_cubes(uint64_t list, const float* vertices, uint32_t vertex_count);
int32_t loi_d3d12_renderer_end(uint64_t list);
void loi_d3d12_renderer_shutdown(void);

#ifdef __cplusplus
}
#endif
#endif
