#ifndef CONVEX_EMBEDDED_MOBILE_H
#define CONVEX_EMBEDDED_MOBILE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct CemBuffer {
  uint8_t *ptr;
  uintptr_t len;
  uintptr_t capacity;
} CemBuffer;

const char *cem_bridge_contract_id(void);

const char *cem_wire_contract_id(void);

const char *cem_storage_binding_contract_id(void);

uint64_t cem_open_path(const char *path, const char *selector_key,
                       const char *default_identity_key, CemBuffer *error);

CemBuffer cem_delete_path(const char *path);

CemBuffer cem_request(uint64_t handle, const uint8_t *bytes, uintptr_t len);

bool cem_frame(uint64_t handle, const uint8_t *bytes, uintptr_t len, CemBuffer *error);

double cem_clock_read_value(uint64_t handle, CemBuffer *error);

bool cem_export_file(uint64_t handle, const char *key, const char *path, CemBuffer *error);

CemBuffer cem_file_chunk(uint64_t handle, int64_t content, uint32_t index, CemBuffer *error);

CemBuffer cem_file_append(uint64_t handle, int64_t stage, const uint8_t *bytes, uintptr_t len);

CemBuffer cem_close(uint64_t handle);

void cem_buffer_free(CemBuffer buffer);

#endif
