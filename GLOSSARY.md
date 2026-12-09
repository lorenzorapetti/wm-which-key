# Glossary

**Submap**: A named set of key bindings that the compositor switches into and stays in until it leaves. The compositor owns its keys and actions. Each compositor's own word for it (Hyprland "submap", others "mode") maps onto this term.

**Popup**: The small on-screen panel that lists the binds of the active Submap. It shows information only; it never takes keyboard input.

**Bind**: A key combination the compositor maps to an action, inside one Submap or the default layer. Entering, leaving or switching Submaps is itself an action.

**Hint**: One entry in the Popup: a key combination and its label, shown for one Bind.

**Override**: The user's correction to how one Bind appears as a Hint (its label, whether it is hidden, or whether it enters or exits a Submap), named by its Submap and key combination.

**Breadcrumb**: The chain of Submaps shown as the Popup's header, outermost first: one chip per Submap, the enclosing ones dim and the active one highlighted. Where the compositor does not nest Submaps it is a single chip.
