// Portals of a sandbox while it advances; not part of the C ABI.
#ifndef FV_SHIM_PORTAL_H
#define FV_SHIM_PORTAL_H

class CHmsPortalHook;

namespace fv_shim {

struct PortalState;

// The physics of this thread asks `state` while this lives. NULL: it asks nobody, as without portals.
class PortalScope {
public:
    explicit PortalScope(PortalState *state) noexcept;
    ~PortalScope();
    PortalScope(const PortalScope &) = delete;
    PortalScope &operator=(const PortalScope &) = delete;

private:
    CHmsPortalHook *previous_;
};

}  // namespace fv_shim

#endif
