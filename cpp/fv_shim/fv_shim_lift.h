// Lifts of a sandbox while it advances; not part of the C ABI.
#ifndef FV_SHIM_LIFT_H
#define FV_SHIM_LIFT_H

#include <cstdint>

class CHmsPortalHook;
struct FvSandbox;

namespace fv_shim {

struct LiftState;

// The physics of this thread asks `state` while this lives, and after it whoever was asked before. NULL: nothing changes.
class LiftScope {
public:
    explicit LiftScope(LiftState *state) noexcept;
    ~LiftScope();
    LiftScope(const LiftScope &) = delete;
    LiftScope &operator=(const LiftScope &) = delete;

private:
    CHmsPortalHook *previous_;
    bool set_;
};

// Of the lift that carries the car, m/s: what is taken off the car before the tick, and the speed of the lift in it, which
// is added after it. false: none, or it stands still.
bool CarriedBy(const LiftState &state, float (&off)[3], float (&velocity)[3]) noexcept;

// The car was put somewhere else.
void LeaveLift(LiftState &state) noexcept;

}  // namespace fv_shim

#endif
