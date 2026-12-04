# Build and run the C ABI smoke test against the Rust static libraries.
# macOS is the target environment; the Windows build is only checked by compiling
# the same test with clang -fsyntax-only (no MSVC link step here).

RUST_DIR ?= ..
CC       ?= clang
CFLAGS   ?= -std=c99 -Wall -Wextra -Werror -Iinclude
LIBS_MAC := $(RUST_DIR)/target/release/libnv_ffi.a

.PHONY: all rust smoke syntax clean

all: smoke

rust:
	cd $(RUST_DIR) && cargo build --release -p nv-ffi

smoke: rust
	$(CC) $(CFLAGS) tests/ffi_smoke.c $(LIBS_MAC) -o build/ffi_smoke
	./build/ffi_smoke

# Compile-only check that works on any host with clang (including Windows).
syntax:
	$(CC) $(CFLAGS) -fsyntax-only tests/include_all.c
	$(CC) $(CFLAGS) -fsyntax-only tests/ffi_smoke.c
	$(CC) -std=c++17 -Wall -Wextra -Werror -Iinclude -fsyntax-only tests/include_all.c

clean:
	rm -rf build
