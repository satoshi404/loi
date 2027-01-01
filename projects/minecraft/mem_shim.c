#include <stdint.h>
#include <stdlib.h>
#include <string.h>

uint64_t loi_mem_alloc(uint32_t bytes) { return (uint64_t)(uintptr_t)calloc(1, bytes); }
void loi_mem_free(uint64_t p) { free((void*)(uintptr_t)p); }
void loi_mem_set_i32(uint64_t p, uint32_t idx, int32_t v) { ((int32_t*)(uintptr_t)p)[idx] = v; }
int32_t loi_mem_get_i32(uint64_t p, uint32_t idx) { return ((int32_t*)(uintptr_t)p)[idx]; }
void loi_mem_set_f32(uint64_t p, uint32_t idx, float v) { ((float*)(uintptr_t)p)[idx] = v; }
float loi_mem_get_f32(uint64_t p, uint32_t idx) { return ((float*)(uintptr_t)p)[idx]; }
uint32_t loi_mem_u32(uint64_t p, uint32_t idx) { return ((uint32_t*)(uintptr_t)p)[idx]; }
