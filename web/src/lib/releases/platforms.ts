import type { Platform } from '#lib/api/generated/Platform.ts';

export const platformNames: Record<Platform, string> = {
	youtube: 'YouTube',
	tiktok: 'TikTok',
	instagram: 'Instagram',
	x: 'X'
};

export const platforms = Object.keys(platformNames) as Platform[];
