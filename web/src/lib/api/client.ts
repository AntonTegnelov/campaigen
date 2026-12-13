import type { Brand } from './generated/Brand';
import type { BrandInput } from './generated/BrandInput';
import type { Campaign } from './generated/Campaign';
import type { CampaignInput } from './generated/CampaignInput';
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

/** The server's own explanation of a failed request, or the status line. */
async function failureMessage(response: Response): Promise<string> {
	const text = await response.text();
	try {
		const parsed: unknown = JSON.parse(text);
		if (typeof parsed === 'object' && parsed !== null && 'error' in parsed) {
			return String(parsed.error);
		}
	} catch {
		// Not JSON: the server's request parser answers in plain text.
	}
	return text || `${String(response.status)} ${response.statusText}`;
}

async function send(path: string, init?: RequestInit): Promise<Response> {
	const response = await fetch(path, init);
	if (!response.ok) {
		throw new ApiError(response.status, await failureMessage(response));
	}
	return response;
}

async function sendJson<T>(method: string, path: string, body?: unknown): Promise<T> {
	const response = await send(path, {
		method,
		headers: { 'content-type': 'application/json' },
		body: body === undefined ? undefined : JSON.stringify(body)
	});
	return (await response.json()) as T;
}

/** The signed-in user, or `null` when nobody is signed in. */
export async function fetchMe(): Promise<Me | null> {
	try {
		return await sendJson<Me>('GET', '/api/v1/me');
	} catch (error) {
		if (error instanceof ApiError && error.status === 401) {
			return null;
		}
		throw error;
	}
}

export function switchOrganisation(organisationId: string): Promise<Me> {
	const body: SwitchOrganisation = { organisation_id: organisationId };
	return sendJson('PUT', '/api/v1/session/active-organisation', body);
}

export async function signOut(): Promise<void> {
	await send('/auth/sign-out', { method: 'POST' });
}

export function listBrands(): Promise<Brand[]> {
	return sendJson('GET', '/api/v1/brands');
}

export function createBrand(input: BrandInput): Promise<Brand> {
	return sendJson('POST', '/api/v1/brands', input);
}

export function updateBrand(id: string, input: BrandInput): Promise<Brand> {
	return sendJson('PUT', `/api/v1/brands/${id}`, input);
}

export async function deleteBrand(id: string): Promise<void> {
	await send(`/api/v1/brands/${id}`, { method: 'DELETE' });
}

export function listCampaigns(): Promise<Campaign[]> {
	return sendJson('GET', '/api/v1/campaigns');
}

export function createCampaign(input: CampaignInput): Promise<Campaign> {
	return sendJson('POST', '/api/v1/campaigns', input);
}

export function updateCampaign(id: string, input: CampaignInput): Promise<Campaign> {
	return sendJson('PUT', `/api/v1/campaigns/${id}`, input);
}

export async function deleteCampaign(id: string): Promise<void> {
	await send(`/api/v1/campaigns/${id}`, { method: 'DELETE' });
}
