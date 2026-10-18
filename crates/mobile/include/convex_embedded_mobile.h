#ifndef CONVEX_EMBEDDED_MOBILE_H
#define CONVEX_EMBEDDED_MOBILE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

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

typedef void (*CemSettle)(void *context, CemBuffer reply);

bool cem_call(uint64_t handle, const uint8_t *bytes, uintptr_t len, void *context,
              CemSettle settle);

bool cem_frame(uint64_t handle, uint32_t socket, const uint8_t *bytes, uintptr_t len,
               CemBuffer *error);

double cem_clock_read_value(uint64_t handle, CemBuffer *error);

bool cem_export_file(uint64_t handle, const char *key, const char *path, CemBuffer *error);

CemBuffer cem_file_chunk(uint64_t handle, int64_t content, uint32_t index, uintptr_t *start,
                         CemBuffer *error);

CemBuffer cem_file_append(uint64_t handle, int64_t stage, const uint8_t *bytes, uintptr_t len);

CemBuffer cem_close(uint64_t handle);

typedef struct CemRowSink {
  void *context;
  void (*row)(void *context);
  void (*field)(void *context, uintptr_t index);
  void (*key)(void *context, const uint8_t *name, uintptr_t len);
  void (*null)(void *context);
  void (*boolean)(void *context, bool value);
  void (*number)(void *context, double value);
  void (*bigint)(void *context, int64_t value);
  void (*string)(void *context, const uint8_t *text, uintptr_t len);
  void (*bytes)(void *context, const uint8_t *data, uintptr_t len);
  void (*commit_ts)(void *context);
  void (*array)(void *context, uintptr_t items);
  void (*object)(void *context, uintptr_t fields);
  void (*close)(void *context, uint32_t depth, double bytes, bool binary, double size,
                const double *records);
  void (*end)(void *context, uint32_t depth, double bytes, bool binary, double size);
} CemRowSink;

bool cem_rows_walk(const uint8_t *names, uintptr_t names_len, const uint8_t *rows,
                   uintptr_t rows_len, const CemRowSink *sink, CemBuffer *error);

void cem_buffer_free(CemBuffer buffer);

#ifdef __cplusplus
}
#endif

#endif
