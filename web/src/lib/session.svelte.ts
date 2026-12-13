import type { Me } from '#lib/api/generated/Me.ts';

/**
 * The signed-in user, shared by every page. `undefined` while loading,
 * `null` when nobody is signed in.
 */
export const session: { me: Me | null | undefined } = $state({ me: undefined });
