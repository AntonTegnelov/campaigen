import type { Me } from './generated/Me';
import type { SwitchOrganisation } from './generated/SwitchOrganisation';

export class ApiError extends Error {
	constructor(
		readonly status: number,
		message: string
	) {
		super(message);
	}
}

async function send(path: string, init?: RequestInit): Promise<Response> {
	const response = await fetch(path, init);
	if (!response.ok) {
		throw new ApiError(
			response.status,
			`${init?.method ?? 'GET'} ${path}: ${String(response.status)}`
		);
	}
	return response;
}

/** The signed-in user, or `null` when nobody is signed in. */
export async function fetchMe(): Promise<Me | null> {
	try {
		return (await (await send('/api/v1/me')).json()) as Me;
	} catch (error) {
		if (error instanceof ApiError && error.status === 401) {
			return null;
		}
		throw error;
	}
}

export async function switchOrganisation(organisationId: string): Promise<Me> {
	const body: SwitchOrganisation = { organisation_id: organisationId };
	const response = await send('/api/v1/session/active-organisation', {
		method: 'PUT',
		headers: { 'content-type': 'application/json' },
		body: JSON.stringify(body)
	});
	return (await response.json()) as Me;
}

export async function signOut(): Promise<void> {
	await send('/auth/sign-out', { method: 'POST' });
}
