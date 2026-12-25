// What CellX adds to DuckDB, set on each database right after it is opened:
//
// 1. Secure random numbers for DuckDB's own AES-256-GCM encryption. DuckDB
//    writes encrypted files only with the `httpfs` extension (OpenSSL), which
//    CellX does not have: its bundled Mbed TLS module makes nonces and the key
//    of spilled data with pcg32, from which the key can be computed
//    (CVE-2025-64429), so DuckDB refuses to write with it. Here the same
//    module gets its random numbers from the operating system. The cipher, the
//    file format and everything else stay DuckDB's.
// 2. A file system for `cellx-sealed://` paths, so that DuckDB can read a
//    temporary CSV that is encrypted on disk (see sealed.rs).
//
// This uses DuckDB's internal C++ headers: check it when DuckDB is upgraded.

#include "duckdb/main/capi/capi_internal.hpp"
#include "duckdb/common/exception.hpp"
#include "duckdb/common/file_system.hpp"
#include "duckdb/common/string_util.hpp"
#include "duckdb/main/config.hpp"
#include "duckdb/main/database.hpp"
#include "duckdb/storage/storage_info.hpp"
#include "mbedtls_wrapper.hpp"

#include <cstdint>
#include <cstring>

using namespace duckdb;

extern "C" {
// Implemented in duck_secure.rs. Zero is success; none of them unwinds.
struct cellx_callbacks {
	int32_t (*random)(uint8_t *out, uint64_t len);
	void *(*open)(const char *path, uint64_t path_len, uint64_t *size);
	int32_t (*read)(void *file, uint64_t at, uint8_t *out, uint64_t len);
	void (*close)(void *file);
};
}

namespace {

using MbedState = duckdb_mbedtls::MbedTlsWrapper::AESStateMBEDTLS;
using MbedFactory = duckdb_mbedtls::MbedTlsWrapper::AESStateMBEDTLSFactory;

class SecureState : public MbedState {
public:
	SecureState(unique_ptr<EncryptionStateMetadata> metadata, cellx_callbacks calls_p)
	    : MbedState(std::move(metadata)), calls(calls_p) {
	}

	void GenerateRandomData(data_ptr_t data, idx_t len) override {
		if (calls.random(data, len) != 0) {
			throw IOException("CellX: the operating system gave no random numbers");
		}
	}

private:
	cellx_callbacks calls;
};

class SecureFactory : public MbedFactory {
public:
	explicit SecureFactory(cellx_callbacks calls_p) : calls(calls_p) {
	}

	shared_ptr<EncryptionState> CreateEncryptionState(unique_ptr<EncryptionStateMetadata> metadata) const override {
		return make_shared_ptr<SecureState>(std::move(metadata), calls);
	}

private:
	cellx_callbacks calls;
};

class SealedHandle : public FileHandle {
public:
	SealedHandle(FileSystem &fs, const string &path, FileOpenFlags flags, cellx_callbacks calls_p, void *file_p,
	             idx_t size_p)
	    : FileHandle(fs, path, flags), calls(calls_p), file(file_p), size(size_p) {
	}
	~SealedHandle() override {
		Close();
	}
	void Close() override {
		if (file) {
			calls.close(file);
			file = nullptr;
		}
	}

	cellx_callbacks calls;
	void *file;
	idx_t size;
	idx_t position = 0;
};

class SealedFileSystem : public FileSystem {
public:
	explicit SealedFileSystem(cellx_callbacks calls_p) : calls(calls_p) {
	}

	bool CanHandleFile(const string &path) override {
		return StringUtil::StartsWith(path, "cellx-sealed://");
	}
	std::string GetName() const override {
		return "CellxSealedFileSystem";
	}

	unique_ptr<FileHandle> OpenFile(const string &path, FileOpenFlags flags,
	                                optional_ptr<FileOpener> opener = nullptr) override {
		if (flags.OpenForWriting()) {
			throw PermissionException("CellX temporary files are read-only");
		}
		uint64_t size = 0;
		auto file = calls.open(path.c_str(), path.size(), &size);
		if (!file) {
			if (flags.ReturnNullIfNotExists()) {
				return nullptr;
			}
			throw IOException("CellX temporary file not found");
		}
		return make_uniq<SealedHandle>(*this, path, flags, calls, file, size);
	}

	void Read(FileHandle &handle, void *buffer, int64_t nr_bytes, idx_t location) override {
		auto &h = static_cast<SealedHandle &>(handle);
		auto len = static_cast<idx_t>(nr_bytes);
		if (nr_bytes < 0 || location > h.size || len > h.size - location ||
		    calls.read(h.file, location, static_cast<uint8_t *>(buffer), len) != 0) {
			throw IOException("CellX temporary file could not be read");
		}
	}
	int64_t Read(FileHandle &handle, void *buffer, int64_t nr_bytes) override {
		auto &h = static_cast<SealedHandle &>(handle);
		auto left = h.size - MinValue<idx_t>(h.position, h.size);
		auto len = MinValue<idx_t>(static_cast<idx_t>(MaxValue<int64_t>(nr_bytes, 0)), left);
		if (len > 0) {
			Read(handle, buffer, static_cast<int64_t>(len), h.position);
			h.position += len;
		}
		return static_cast<int64_t>(len);
	}

	int64_t GetFileSize(FileHandle &handle) override {
		return static_cast<int64_t>(static_cast<SealedHandle &>(handle).size);
	}
	timestamp_t GetLastModifiedTime(FileHandle &) override {
		return timestamp_t(0);
	}
	FileType GetFileType(FileHandle &) override {
		return FileType::FILE_TYPE_REGULAR;
	}
	bool FileExists(const string &path, optional_ptr<FileOpener> opener = nullptr) override {
		uint64_t size = 0;
		auto file = calls.open(path.c_str(), path.size(), &size);
		if (file) {
			calls.close(file);
		}
		return file != nullptr;
	}
	bool IsPipe(const string &, optional_ptr<FileOpener> opener = nullptr) override {
		return false;
	}
	vector<OpenFileInfo> Glob(const string &path, FileOpener *opener = nullptr) override {
		vector<OpenFileInfo> found;
		if (FileExists(path)) {
			found.emplace_back(path);
		}
		return found;
	}
	void Seek(FileHandle &handle, idx_t location) override {
		static_cast<SealedHandle &>(handle).position = location;
	}
	void Reset(FileHandle &handle) override {
		static_cast<SealedHandle &>(handle).position = 0;
	}
	idx_t SeekPosition(FileHandle &handle) override {
		return static_cast<SealedHandle &>(handle).position;
	}
	bool CanSeek() override {
		return true;
	}
	bool OnDiskFile(FileHandle &) override {
		return true;
	}

private:
	cellx_callbacks calls;
};

} // namespace

extern "C" int32_t cellx_secure_database(duckdb_database database, const cellx_callbacks *calls) {
	try {
		auto wrapper = reinterpret_cast<DatabaseWrapper *>(database);
		auto &instance = *wrapper->database->instance;
		DBConfig::GetConfig(instance).encryption_util = make_shared_ptr<SecureFactory>(*calls);
		FileSystem::GetFileSystem(instance).RegisterSubSystem(make_uniq<SealedFileSystem>(*calls));
		return 0;
	} catch (...) {
		return 1;
	}
}
