// kweb's host of a Content Decryption Module (Widevine's): the CDM's calls of its host
// (`cdm::Host_10`) handed to Rust, and Rust's calls of the CDM. All on one thread, the
// CDM's own (src/widevine.rs). (Kite's own file; the header is Chromium's.)
#include "content_decryption_module.h"

#include <cstring>
#include <ctime>
#include <string>
#include <vector>

extern "C" {
// Rust's side (src/widevine.rs): `owner` is the Rust instance the host was made for.
void kweb_cdm_on_initialized(void* owner, bool success);
void kweb_cdm_on_key_status(void* owner, uint32_t promise, uint32_t status);
void kweb_cdm_on_new_session(void* owner, uint32_t promise, const char* id, uint32_t id_size);
void kweb_cdm_on_resolve(void* owner, uint32_t promise);
void kweb_cdm_on_reject(void* owner, uint32_t promise, uint32_t exception, uint32_t code, const char* message, uint32_t message_size);
void kweb_cdm_on_message(void* owner, const char* id, uint32_t id_size, uint32_t kind, const char* message, uint32_t message_size);
void kweb_cdm_on_keys(void* owner, const char* id, uint32_t id_size, const uint8_t* ids, const uint32_t* statuses, uint32_t count);
void kweb_cdm_on_expiration(void* owner, const char* id, uint32_t id_size, double time);
void kweb_cdm_on_closed(void* owner, const char* id, uint32_t id_size);
void kweb_cdm_set_timer(void* owner, int64_t delay_ms, void* context);
// Tasks for later (a file's answer, output protection's): done after the call that asked.
void kweb_cdm_later(void* owner, void (*task)(void*), void* data);
// The CDM's files: one read (its bytes in `data`, to be given back with kweb_cdm_free; false:
// a name not allowed), one written.
bool kweb_cdm_file_load(void* owner, const char* name, uint32_t size, uint8_t** data, uint32_t* length);
bool kweb_cdm_file_store(void* owner, const char* name, uint32_t size, const uint8_t* data, uint32_t length);
void kweb_cdm_free(uint8_t* data, uint32_t length);
}

namespace {

struct Buffer : cdm::Buffer {
  std::vector<uint8_t> bytes;
  uint32_t size = 0;
  explicit Buffer(uint32_t capacity) : bytes(capacity) {}
  void Destroy() override { delete this; }
  uint32_t Capacity() const override { return bytes.size(); }
  uint8_t* Data() override { return bytes.data(); }
  void SetSize(uint32_t new_size) override { size = new_size; }
  uint32_t Size() const override { return size; }
};

struct Block : cdm::DecryptedBlock {
  cdm::Buffer* buffer = nullptr;
  int64_t timestamp = 0;
  void SetDecryptedBuffer(cdm::Buffer* b) override { buffer = b; }
  cdm::Buffer* DecryptedBuffer() override { return buffer; }
  void SetTimestamp(int64_t t) override { timestamp = t; }
  int64_t Timestamp() const override { return timestamp; }
};

struct Host;

// Files a CDM keeps: in the site's folder of the profile, or in memory (src/widevine.rs).
struct File : cdm::FileIO {
  Host* host;
  cdm::FileIOClient* client;
  std::string name;
  std::vector<uint8_t> bytes;
  bool allowed = false;
  File(Host* h, cdm::FileIOClient* c) : host(h), client(c) {}
  void Open(const char*, uint32_t) override;
  void Read() override;
  void Write(const uint8_t* data, uint32_t size) override;
  void Close() override { delete this; }
};

struct Host : cdm::Host_10 {
  void* owner;
  cdm::ContentDecryptionModule_10* cdm = nullptr;
  explicit Host(void* o) : owner(o) {}
  cdm::Buffer* Allocate(uint32_t capacity) override { return new Buffer(capacity); }
  void SetTimer(int64_t delay_ms, void* context) override { kweb_cdm_set_timer(owner, delay_ms, context); }
  cdm::Time GetCurrentWallTime() override { return static_cast<double>(time(nullptr)); }
  void OnInitialized(bool success) override { kweb_cdm_on_initialized(owner, success); }
  void OnResolveKeyStatusPromise(uint32_t promise, cdm::KeyStatus status) override { kweb_cdm_on_key_status(owner, promise, status); }
  void OnResolveNewSessionPromise(uint32_t promise, const char* id, uint32_t size) override { kweb_cdm_on_new_session(owner, promise, id, size); }
  void OnResolvePromise(uint32_t promise) override { kweb_cdm_on_resolve(owner, promise); }
  void OnRejectPromise(uint32_t promise, cdm::Exception exception, uint32_t code, const char* message, uint32_t size) override {
    kweb_cdm_on_reject(owner, promise, exception, code, message, size);
  }
  void OnSessionMessage(const char* id, uint32_t id_size, cdm::MessageType kind, const char* message, uint32_t size) override {
    kweb_cdm_on_message(owner, id, id_size, kind, message, size);
  }
  void OnSessionKeysChange(const char* id, uint32_t id_size, bool, const cdm::KeyInformation* keys, uint32_t count) override {
    std::vector<uint8_t> ids;
    std::vector<uint32_t> statuses;
    for (uint32_t i = 0; i < count; i++) {
      // (Key ids of 16 bytes, as CENC has them; others are passed over.)
      if (keys[i].key_id_size != 16) continue;
      ids.insert(ids.end(), keys[i].key_id, keys[i].key_id + 16);
      statuses.push_back(keys[i].status);
    }
    kweb_cdm_on_keys(owner, id, id_size, ids.data(), statuses.data(), statuses.size());
  }
  void OnExpirationChange(const char* id, uint32_t id_size, cdm::Time time) override { kweb_cdm_on_expiration(owner, id, id_size, time); }
  void OnSessionClosed(const char* id, uint32_t id_size) override { kweb_cdm_on_closed(owner, id, id_size); }
  // No platform verification and no output protection to tell of: answered "none".
  void SendPlatformChallenge(const char*, uint32_t, const char*, uint32_t) override {
    kweb_cdm_later(owner, [](void* h) {
      cdm::PlatformChallengeResponse response{};
      static_cast<Host*>(h)->cdm->OnPlatformChallengeResponse(response);
    }, this);
  }
  void EnableOutputProtection(uint32_t) override {}
  void QueryOutputProtectionStatus() override {
    kweb_cdm_later(owner, [](void* h) { static_cast<Host*>(h)->cdm->OnQueryOutputProtectionStatus(cdm::kQuerySucceeded, 0, 0); }, this);
  }
  void OnDeferredInitializationDone(cdm::StreamType, cdm::Status) override {}
  cdm::FileIO* CreateFileIO(cdm::FileIOClient* client) override { return new File(this, client); }
  void RequestStorageId(uint32_t version) override {
    struct Ask { Host* host; uint32_t version; };
    kweb_cdm_later(owner, [](void* a) {
      auto* ask = static_cast<Ask*>(a);
      ask->host->cdm->OnStorageId(ask->version, nullptr, 0);
      delete ask;
    }, new Ask{this, version});
  }
};

void File::Open(const char* file_name, uint32_t size) {
  name.assign(file_name, size);
  uint8_t* data = nullptr;
  uint32_t length = 0;
  allowed = kweb_cdm_file_load(host->owner, name.data(), name.size(), &data, &length);
  if (data != nullptr) {
    bytes.assign(data, data + length);
    kweb_cdm_free(data, length);
  }
  kweb_cdm_later(host->owner, [](void* f) {
    auto* file = static_cast<File*>(f);
    file->client->OnOpenComplete(file->allowed ? cdm::FileIOClient::Status::kSuccess : cdm::FileIOClient::Status::kError);
  }, this);
}
void File::Read() {
  kweb_cdm_later(host->owner, [](void* f) {
    auto* file = static_cast<File*>(f);
    file->client->OnReadComplete(cdm::FileIOClient::Status::kSuccess, file->bytes.data(), file->bytes.size());
  }, this);
}
void File::Write(const uint8_t* data, uint32_t size) {
  bytes.assign(data, data + size);
  allowed = kweb_cdm_file_store(host->owner, name.data(), name.size(), data, size);
  kweb_cdm_later(host->owner, [](void* f) {
    auto* file = static_cast<File*>(f);
    file->client->OnWriteComplete(file->allowed ? cdm::FileIOClient::Status::kSuccess : cdm::FileIOClient::Status::kError);
  }, this);
}

void* host_for(int version, void* host) {
  return version == cdm::Host_10::kVersion ? static_cast<cdm::Host_10*>(static_cast<Host*>(host)) : nullptr;
}

}  // namespace

extern "C" {

typedef void* (*CreateCdm)(int, const char*, uint32_t, GetCdmHostFunc, void*);

// A CDM of version 10 made by the library's CreateCdmInstance, with a host for `owner`; null
// if the library has none.
void* kweb_cdm_create(void* create, const char* key_system, void* owner) {
  auto* host = new Host(owner);
  auto* made = reinterpret_cast<CreateCdm>(create)(cdm::ContentDecryptionModule_10::kVersion, key_system, strlen(key_system), host_for, host);
  if (made == nullptr) {
    delete host;
    return nullptr;
  }
  host->cdm = static_cast<cdm::ContentDecryptionModule_10*>(made);
  return host;
}

void kweb_cdm_destroy(void* h) {
  auto* host = static_cast<Host*>(h);
  host->cdm->Destroy();
  delete host;
}

// No distinctive identifier; persistent state (files) where the page's configuration asked for it.
void kweb_cdm_initialize(void* h, bool persistent_state) { static_cast<Host*>(h)->cdm->Initialize(false, persistent_state, false); }

void kweb_cdm_create_session(void* h, uint32_t promise, uint32_t init_type, const uint8_t* data, uint32_t size) {
  static_cast<Host*>(h)->cdm->CreateSessionAndGenerateRequest(promise, cdm::kTemporary, static_cast<cdm::InitDataType>(init_type), data, size);
}

void kweb_cdm_update_session(void* h, uint32_t promise, const char* id, uint32_t id_size, const uint8_t* response, uint32_t size) {
  static_cast<Host*>(h)->cdm->UpdateSession(promise, id, id_size, response, size);
}

void kweb_cdm_close_session(void* h, uint32_t promise, const char* id, uint32_t id_size) {
  static_cast<Host*>(h)->cdm->CloseSession(promise, id, id_size);
}

void kweb_cdm_remove_session(void* h, uint32_t promise, const char* id, uint32_t id_size) {
  static_cast<Host*>(h)->cdm->RemoveSession(promise, id, id_size);
}

void kweb_cdm_set_server_certificate(void* h, uint32_t promise, const uint8_t* data, uint32_t size) {
  static_cast<Host*>(h)->cdm->SetServerCertificate(promise, data, size);
}

// `hdcp`: the HDCP version asked for, as the CDM numbers them (0 none, 1 "1.0" … 9 "2.3").
void kweb_cdm_get_status_for_policy(void* h, uint32_t promise, uint32_t hdcp) {
  cdm::Policy policy{static_cast<cdm::HdcpVersion>(hdcp)};
  static_cast<Host*>(h)->cdm->GetStatusForPolicy(promise, policy);
}

void kweb_cdm_timer_expired(void* h, void* context) { static_cast<Host*>(h)->cdm->TimerExpired(context); }

void kweb_cdm_run_later(void (*task)(void*), void* data) { task(data); }

// A sample decrypted (scheme: 1 cenc, 2 cbcs); its bytes written to `out` (of the size the
// result says, up to `out_size`). The CDM's status: 0 done, 2 no key, 4 failed.
uint32_t kweb_cdm_decrypt(void* h, const uint8_t* data, uint32_t size, uint32_t scheme, const uint8_t* key_id, const uint8_t* iv,
                          uint32_t iv_size, const uint32_t* subsamples, uint32_t subsample_count, uint32_t crypt, uint32_t skip,
                          int64_t timestamp, uint8_t* out, uint32_t out_size, uint32_t* written) {
  std::vector<cdm::SubsampleEntry> entries(subsample_count);
  for (uint32_t i = 0; i < subsample_count; i++) entries[i] = {subsamples[2 * i], subsamples[2 * i + 1]};
  cdm::InputBuffer_2 input{};
  input.data = data;
  input.data_size = size;
  input.encryption_scheme = static_cast<cdm::EncryptionScheme>(scheme);
  input.key_id = key_id;
  input.key_id_size = 16;
  input.iv = iv;
  input.iv_size = iv_size;
  input.subsamples = entries.data();
  input.num_subsamples = subsample_count;
  input.pattern = {crypt, skip};
  input.timestamp = timestamp;
  Block block;
  cdm::Status status = static_cast<Host*>(h)->cdm->Decrypt(input, &block);
  *written = 0;
  if (status == cdm::kSuccess && block.buffer != nullptr) {
    uint32_t n = block.buffer->Size() < out_size ? block.buffer->Size() : out_size;
    memcpy(out, block.buffer->Data(), n);
    *written = n;
  }
  if (block.buffer != nullptr) block.buffer->Destroy();
  return status;
}

}  // extern "C"
