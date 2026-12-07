// A `wasi_snapshot_preview1` import object for a command module, over the host's `fs.read` capability.
//
// Hand-written from the witx files named in docs/sources.md. It protects nothing: the page is untrusted to the host,
// which checks every path again. Files are read-only; arguments, environment, clocks, random, standard output and exit
// are answered here; there are no sockets. Waiting is JavaScript Promise Integration (WebAssembly.Suspending).
//
//   wasihostPreview1.jspi()                  whether this engine can run it
//   wasihostPreview1.connect(url, options)   -> { grant, request(method, octets), close() }
//   wasihostPreview1.run({ module, fs, args, env, stdout, stderr }) -> exit code
"use strict";

(() => {
  const MODULE = "wasi_snapshot_preview1";

  // typenames.witx: `errno`, by position.
  const E = Object.freeze({
    success: 0, acces: 2, badf: 8, fault: 21, ilseq: 25, inval: 28, io: 29, isdir: 31, mfile: 33,
    nametoolong: 37, noent: 44, nomem: 48, nosys: 52, notdir: 54, notsup: 58, rofs: 69, notcapable: 76,
  });
  // `filetype`, `oflags` and the bits of `rights`.
  const CHARACTER_DEVICE = 2, DIRECTORY = 3, REGULAR_FILE = 4;
  const O_CREAT = 1, O_DIRECTORY = 2, O_EXCL = 4, O_TRUNC = 8;
  const right = (bit) => 1n << BigInt(bit);
  const FD_READ = right(1), FD_WRITE = right(6), PATH_OPEN = right(13);
  const PATH_FILESTAT_GET = right(18), FD_FILESTAT_GET = right(21);

  // Imports that would change the directory. Anything else that is not served answers `nosys`.
  const CHANGES = [
    "fd_allocate", "fd_filestat_set_size", "fd_filestat_set_times", "fd_pwrite", "path_create_directory",
    "path_filestat_set_times", "path_link", "path_remove_directory", "path_rename", "path_symlink",
    "path_unlink_file",
  ];

  // The host's protocol (docs/protocol.md) and the one errno for each of its refusals.
  const LIST = 1, READ = 2, STAT = 3;
  const CODE_IO = 7;
  const ERRNO_OF_CODE = {
    1: E.io, 2: E.notsup, 3: E.notcapable, 4: E.acces, 5: E.inval, 6: E.nomem, 7: E.io, 8: E.noent, 9: E.notsup,
  };
  const MAX_DATA = 32 * 1024;
  const MAX_FDS = 64;
  const MAX_IOVECS = 1024;
  const PREOPEN = 3;

  const utf8 = new TextEncoder();

  const jspi = () => typeof WebAssembly.Suspending === "function" && typeof WebAssembly.promising === "function";

  // One WebSocket with one `fs.read` channel. `request` resolves to `{ data }` or `{ code }`.
  function connect(url, options) {
    const ws = options === undefined ? new WebSocket(url) : new WebSocket(url, options);
    ws.binaryType = "arraybuffer";
    const waiting = new Map();
    let last = 0;
    let gone = false;
    let grant;

    const message = (type, channel, ...parts) => {
      const out = new Uint8Array(5 + parts.reduce((n, p) => n + p.length, 0));
      out[0] = type;
      new DataView(out.buffer).setUint32(1, channel, true);
      let at = 5;
      for (const p of parts) {
        out.set(p, at);
        at += p.length;
      }
      return out;
    };
    const u16 = (v) => new Uint8Array([v & 255, v >> 8]);
    const u32 = (v) => new Uint8Array([v & 255, (v >> 8) & 255, (v >> 16) & 255, v >>> 24]);

    // The name of the directory the host grants, or undefined.
    const granted = (bytes) => {
      const v = new DataView(bytes.buffer);
      const text = new TextDecoder();
      let at = 7;
      const take = (n) => bytes.subarray(at, (at += n));
      let found;
      for (let offers = take(1)[0]; offers > 0; offers--) {
        const name = text.decode(take(take(1)[0]));
        take(2);
        for (let grants = take(1)[0]; grants > 0; grants--) {
          const length = v.getUint16(at, true);
          take(2);
          const value = text.decode(take(length));
          if (name === "fs.read") found = value;
        }
      }
      return found;
    };

    const request = (method, payload) => {
      if (gone) return Promise.resolve({ code: CODE_IO });
      const id = ++last;
      return new Promise((resolve) => {
        waiting.set(id, resolve);
        ws.send(message(7, 1, u32(id), u16(method), payload));
      });
    };
    const close = () => ws.close();

    return new Promise((resolve, reject) => {
      const end = (why) => {
        gone = true;
        for (const answer of waiting.values()) answer({ code: CODE_IO });
        waiting.clear();
        reject(new Error(why));
      };
      ws.onerror = () => end("the host connection failed");
      ws.onclose = () => end("the host connection closed");
      ws.onopen = () => ws.send(message(1, 0, u16(1)));
      ws.onmessage = (event) => {
        const bytes = new Uint8Array(event.data);
        const v = new DataView(event.data);
        if (bytes[0] === 2) {
          grant = granted(bytes);
          if (grant === undefined) {
            resolve({ grant, request, close });
          } else {
            const name = utf8.encode("fs.read");
            ws.send(message(3, 1, new Uint8Array([name.length]), name, u16(1)));
          }
        } else if (bytes[0] === 4) {
          resolve({ grant, request, close });
        } else if (bytes[0] === 8 || bytes[0] === 9) {
          const id = v.getUint32(5, true);
          const answer = waiting.get(id);
          waiting.delete(id);
          if (answer) answer(bytes[0] === 8 ? { data: bytes.slice(9) } : { code: v.getUint16(9, true) });
          else if (bytes[0] === 9) end("the host refused the channel");
        }
      };
    });
  }

  class Exit {
    constructor(code) {
      this.code = code;
    }
  }

  // The import object for `module`, and `bind` for the instance's memory.
  function imports({ module, fs = null, args = [], env = {}, stdout = () => {}, stderr = () => {} }) {
    let memory;
    // Every guest pointer goes through these two; out of range throws RangeError, which becomes `fault`.
    const bytes = (ptr, length) => new Uint8Array(memory.buffer, ptr >>> 0, length >>> 0);
    const view = (ptr, length) => new DataView(memory.buffer, ptr >>> 0, length);
    const iovecs = (ptr, count) => {
      if (count >>> 0 > MAX_IOVECS) return null;
      const v = view(ptr, (count >>> 0) * 8);
      return Array.from({ length: count >>> 0 }, (_, i) =>
        bytes(v.getUint32(8 * i, true), v.getUint32(8 * i + 4, true)));
    };

    // 0 to 2 are the standard streams; 3 is the granted directory, whose path on the host is "".
    const fds = new Map([
      [0, { type: CHARACTER_DEVICE, rights: FD_READ }],
      [1, { type: CHARACTER_DEVICE, rights: FD_WRITE, sink: stdout, text: new TextDecoder() }],
      [2, { type: CHARACTER_DEVICE, rights: FD_WRITE, sink: stderr, text: new TextDecoder() }],
    ]);
    const preopen = fs && fs.grant !== undefined ? utf8.encode("/" + fs.grant) : null;
    if (preopen) {
      fds.set(PREOPEN, {
        type: DIRECTORY, path: "", size: 0n,
        rights: PATH_OPEN | PATH_FILESTAT_GET | FD_FILESTAT_GET,
        // `fd_write` is named here although nothing is writable: the guest's libc drops from `path_open` the rights a
        // directory does not pass on, and an open for writing would then look like one for reading and succeed.
        inheriting: FD_READ | FD_WRITE | PATH_OPEN | PATH_FILESTAT_GET | FD_FILESTAT_GET,
      });
    }

    // The host path that a guest path under `dir` names. It is not judged here: the host does that.
    const hostPath = (dirfd, ptr, length) => {
      const dir = fds.get(dirfd);
      if (!dir) return { errno: E.badf };
      if (dir.type !== DIRECTORY) return { errno: E.notdir };
      if (length >>> 0 > MAX_DATA - 1024) return { errno: E.nametoolong };
      let name;
      try {
        name = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes(ptr, length).slice());
      } catch (e) {
        if (e instanceof TypeError) return { errno: E.ilseq };
        throw e;
      }
      if (name === "") return { errno: E.noent };
      if (name === ".") return { path: dir.path };
      return { path: dir.path === "" ? name : dir.path + "/" + name };
    };

    const stat = async (path) => {
      const { data, code } = await fs.request(STAT, utf8.encode(path));
      if (code !== undefined) return { errno: ERRNO_OF_CODE[code] ?? E.io };
      const size = new DataView(data.buffer, data.byteOffset + 1, 8).getBigUint64(0, true);
      return { type: data[0] === 1 ? DIRECTORY : REGULAR_FILE, size };
    };

    const filestat = (out, type, size) => {
      bytes(out.byteOffset, 64).fill(0);
      out.setUint8(16, type);
      out.setBigUint64(24, 1n, true);
      out.setBigUint64(32, size, true);
    };

    const strings = (list) => ({
      sizes: (countPtr, sizePtr) => {
        view(countPtr, 4).setUint32(0, list.length, true);
        view(sizePtr, 4).setUint32(0, list.reduce((n, s) => n + utf8.encode(s).length + 1, 0), true);
        return E.success;
      },
      get: (pointersPtr, bufferPtr) => {
        let at = bufferPtr >>> 0;
        list.forEach((s, i) => {
          const value = utf8.encode(s + "\0");
          view((pointersPtr >>> 0) + 4 * i, 4).setUint32(0, at, true);
          bytes(at, value.length).set(value);
          at += value.length;
        });
        return E.success;
      },
    });
    const argv = strings(args);
    const environ = strings(Object.entries(env).map(([k, v]) => `${k}=${v}`));

    const local = {
      args_sizes_get: argv.sizes,
      args_get: argv.get,
      environ_sizes_get: environ.sizes,
      environ_get: environ.get,
      clock_time_get: (id, _precision, outPtr) => {
        const out = view(outPtr, 8);
        if (id === 0) out.setBigUint64(0, BigInt(Date.now()) * 1000000n, true);
        else if (id === 1) out.setBigUint64(0, BigInt(Math.round(performance.now() * 1e6)), true);
        else return E.notsup;
        return E.success;
      },
      random_get: (ptr, length) => {
        const all = bytes(ptr, length);
        for (let at = 0; at < all.length; at += 65536) crypto.getRandomValues(all.subarray(at, at + 65536));
        return E.success;
      },
      proc_exit: (code) => {
        throw new Exit(code >>> 0);
      },
      fd_close: (fd) => {
        if (!fds.has(fd)) return E.badf;
        if (fd === PREOPEN) return E.notsup;
        if (fd > PREOPEN) fds.delete(fd);
        return E.success;
      },
      fd_fdstat_get: (fd, outPtr) => {
        const out = view(outPtr, 24);
        const entry = fds.get(fd);
        if (!entry) return E.badf;
        bytes(outPtr, 24).fill(0);
        out.setUint8(0, entry.type);
        out.setBigUint64(8, entry.rights, true);
        out.setBigUint64(16, entry.inheriting ?? 0n, true);
        return E.success;
      },
      fd_filestat_get: (fd, outPtr) => {
        const out = view(outPtr, 64);
        const entry = fds.get(fd);
        if (!entry) return E.badf;
        filestat(out, entry.type, entry.size ?? 0n);
        return E.success;
      },
      fd_prestat_get: (fd, outPtr) => {
        const out = view(outPtr, 8);
        if (fd !== PREOPEN || !preopen) return E.badf;
        out.setUint32(0, 0, true); // tag 0: a directory
        out.setUint32(4, preopen.length, true);
        return E.success;
      },
      fd_prestat_dir_name: (fd, ptr, length) => {
        if (fd !== PREOPEN || !preopen) return E.badf;
        if (length >>> 0 < preopen.length) return E.nametoolong;
        bytes(ptr, preopen.length).set(preopen);
        return E.success;
      },
      fd_write: (fd, iovsPtr, count, writtenPtr) => {
        const written = view(writtenPtr, 4);
        const entry = fds.get(fd);
        if (!entry || !entry.sink) return E.badf;
        const list = iovecs(iovsPtr, count);
        if (!list) return E.inval;
        let total = 0;
        for (const part of list) {
          const text = entry.text.decode(part.slice(), { stream: true });
          if (text) entry.sink(text);
          total += part.length;
        }
        written.setUint32(0, total, true);
        return E.success;
      },
    };

    // These may wait for the host.
    const remote = {
      fd_read: async (fd, iovsPtr, count, readPtr) => {
        const read = view(readPtr, 4);
        const entry = fds.get(fd);
        if (!entry || !(entry.rights & FD_READ)) return entry && entry.type === DIRECTORY ? E.isdir : E.badf;
        const list = iovecs(iovsPtr, count);
        if (!list) return E.inval;
        const wanted = Math.min(list.reduce((n, p) => n + p.length, 0), MAX_DATA);
        let data = new Uint8Array(0); // standard input is always at its end
        if (entry.type === REGULAR_FILE && wanted > 0) {
          const path = utf8.encode(entry.path);
          const payload = new Uint8Array(12 + path.length);
          const v = new DataView(payload.buffer);
          v.setBigUint64(0, entry.offset, true);
          v.setUint32(8, wanted, true);
          payload.set(path, 12);
          const answer = await fs.request(READ, payload);
          if (answer.code !== undefined) return ERRNO_OF_CODE[answer.code] ?? E.io;
          data = answer.data.subarray(0, wanted);
          entry.offset += BigInt(data.length);
        }
        let at = 0;
        for (const part of list) {
          const chunk = data.subarray(at, at + part.length);
          part.set(chunk);
          at += chunk.length;
        }
        read.setUint32(0, at, true);
        return E.success;
      },
      path_filestat_get: async (dirfd, _flags, pathPtr, pathLength, outPtr) => {
        const out = view(outPtr, 64);
        const { path, errno } = hostPath(dirfd, pathPtr, pathLength);
        if (errno !== undefined) return errno;
        const found = await stat(path);
        if (found.errno !== undefined) return found.errno;
        filestat(out, found.type, found.size);
        return E.success;
      },
      path_open: async (dirfd, _dirflags, pathPtr, pathLength, oflags, base, _inheriting, _fdflags, outPtr) => {
        const out = view(outPtr, 4);
        const { path, errno } = hostPath(dirfd, pathPtr, pathLength);
        if (errno !== undefined) return errno;
        if (oflags & (O_CREAT | O_EXCL | O_TRUNC) || base & FD_WRITE) return E.rofs;
        const found = await stat(path);
        if (found.errno !== undefined) return found.errno;
        if (oflags & O_DIRECTORY && found.type !== DIRECTORY) return E.notdir;
        let fd = PREOPEN + 1;
        while (fds.has(fd)) fd++;
        if (fd >= MAX_FDS) return E.mfile;
        const root = fds.get(PREOPEN);
        fds.set(fd, {
          type: found.type, path, size: found.size, offset: 0n,
          rights: found.type === DIRECTORY ? root.rights : FD_READ | FD_FILESTAT_GET,
          inheriting: found.type === DIRECTORY ? root.inheriting : 0n,
        });
        out.setUint32(0, fd, true);
        return E.success;
      },
    };

    const faulting = (e) => {
      if (e instanceof RangeError) return E.fault;
      throw e;
    };
    const served = new Map();
    for (const [name, f] of Object.entries(local)) {
      served.set(name, (...a) => {
        try {
          return f(...a);
        } catch (e) {
          return faulting(e);
        }
      });
    }
    for (const [name, f] of Object.entries(remote)) {
      served.set(name, new WebAssembly.Suspending((...a) => f(...a).catch(faulting)));
    }

    // Exactly what the module declares, and nothing from anywhere else.
    const object = Object.create(null);
    for (const wanted of WebAssembly.Module.imports(module)) {
      if (wanted.module !== MODULE || wanted.kind !== "function") {
        throw new Error(`the module imports ${wanted.module}.${wanted.name}, which is not offered`);
      }
      const stub = CHANGES.includes(wanted.name) ? () => E.rofs : () => E.nosys;
      object[wanted.name] = served.get(wanted.name) ?? stub;
    }
    return {
      object: { [MODULE]: object },
      bind: (m) => {
        memory = m;
      },
    };
  }

  // Instantiates a command module and runs `_start` to its end.
  async function run(options) {
    if (!jspi()) {
      throw new Error("this browser has no JavaScript Promise Integration (WebAssembly.Suspending)");
    }
    const { object, bind } = imports(options);
    const { exports } = await WebAssembly.instantiate(options.module, object);
    bind(exports.memory);
    try {
      await WebAssembly.promising(exports._start)();
      return 0;
    } catch (e) {
      if (e instanceof Exit) return e.code;
      throw e;
    }
  }

  globalThis.wasihostPreview1 = Object.freeze({ jspi, connect, imports, run, E, LIST, READ, STAT });
})();
