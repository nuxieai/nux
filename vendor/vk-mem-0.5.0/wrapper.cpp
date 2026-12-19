#ifdef __ANDROID__
#include <pthread.h>
#include <stddef.h>
#include <stdlib.h>

#define VMA_USE_STL_SHARED_MUTEX 0

class VmaPthreadMutex {
public:
    VmaPthreadMutex() noexcept : m_Mutex(PTHREAD_MUTEX_INITIALIZER) {}
    ~VmaPthreadMutex() noexcept { pthread_mutex_destroy(&m_Mutex); }
    VmaPthreadMutex(const VmaPthreadMutex&) = delete;
    VmaPthreadMutex& operator=(const VmaPthreadMutex&) = delete;
    VmaPthreadMutex(VmaPthreadMutex&&) = delete;
    VmaPthreadMutex& operator=(VmaPthreadMutex&&) = delete;

    void Lock() noexcept { pthread_mutex_lock(&m_Mutex); }
    void Unlock() noexcept { pthread_mutex_unlock(&m_Mutex); }
    bool TryLock() noexcept { return pthread_mutex_trylock(&m_Mutex) == 0; }

private:
    pthread_mutex_t m_Mutex;
};

class VmaPthreadRWMutex {
public:
    VmaPthreadRWMutex() noexcept : m_Lock(PTHREAD_RWLOCK_INITIALIZER) {}
    ~VmaPthreadRWMutex() noexcept { pthread_rwlock_destroy(&m_Lock); }
    VmaPthreadRWMutex(const VmaPthreadRWMutex&) = delete;
    VmaPthreadRWMutex& operator=(const VmaPthreadRWMutex&) = delete;
    VmaPthreadRWMutex(VmaPthreadRWMutex&&) = delete;
    VmaPthreadRWMutex& operator=(VmaPthreadRWMutex&&) = delete;

    void LockRead() noexcept { pthread_rwlock_rdlock(&m_Lock); }
    void UnlockRead() noexcept { pthread_rwlock_unlock(&m_Lock); }
    bool TryLockRead() noexcept { return pthread_rwlock_tryrdlock(&m_Lock) == 0; }
    void LockWrite() noexcept { pthread_rwlock_wrlock(&m_Lock); }
    void UnlockWrite() noexcept { pthread_rwlock_unlock(&m_Lock); }
    bool TryLockWrite() noexcept { return pthread_rwlock_trywrlock(&m_Lock) == 0; }

private:
    pthread_rwlock_t m_Lock;
};

#define VMA_MUTEX VmaPthreadMutex
#define VMA_RW_MUTEX VmaPthreadRWMutex

// Built without libc++_shared.so (-fno-exceptions -fno-rtti, no C++ stdlib):
// VmaBlockMetadata's virtual destructor emits deleting-destructor references to
// sized/unsized operator delete and pure-virtual vtable slots. Mark these weak
// so static links alongside a host C++ runtime or custom allocator never hit
// duplicate-symbol errors.
__attribute__((weak, visibility("hidden"))) extern "C" void __cxa_pure_virtual() {
    __builtin_trap();
}
__attribute__((weak)) void operator delete(void* p) noexcept {
    free(p);
}
__attribute__((weak)) void operator delete(void* p, size_t) noexcept {
    free(p);
}
#endif

#define VMA_IMPLEMENTATION
#include "vk_mem_alloc.h"
