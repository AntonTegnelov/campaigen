import currencyDecimals from '#lib/currency-decimals.json';
import type { BudgetOverview } from '#lib/api/generated/BudgetOverview.ts';
import type { CostCategory } from '#lib/api/generated/CostCategory.ts';
import type { Money } from '#lib/api/generated/Money.ts';
import type { Target } from '#lib/api/generated/Target.ts';

/** The currencies whose minor units have other than two decimals, by ISO 4217. */
const decimals = new Map<string, number>(Object.entries(currencyDecimals));

/**
 * How many decimals a currency's minor units have (2 for SEK, 0 for JPY).
 * Browsers disagree about some currencies, so theirs are not used.
 */
export function fractionDigits(currency: string): number {
	return decimals.get(currency) ?? 2;
}

export function formatMoney(money: Money): string {
	const digits = fractionDigits(money.currency);
	return new Intl.NumberFormat(undefined, {
		style: 'currency',
		currency: money.currency,
		minimumFractionDigits: digits,
		maximumFractionDigits: digits
	}).format(money.amount_minor / 10 ** digits);
}

/**
 * Reads an amount typed as text ("1500", "1 500,50", "-20.5") into minor
 * units without floating point. `null` when the text is not an amount with
 * at most the currency's decimals.
 */
export function toMinorUnits(text: string, currency: string): number | null {
	const digits = fractionDigits(currency);
	const match = /^(-?)(\d+)(?:[.,](\d+))?$/.exec(text.replace(/\s/g, ''));
	if (match === null) {
		return null;
	}
	const [, sign, whole, fraction = ''] = match;
	if (fraction.length > digits) {
		return null;
	}
	const minor = Number(whole + fraction.padEnd(digits, '0'));
	return sign === '-' ? -minor : minor;
}

/** The amount in minor units as text for an input, such as "1500.50". */
export function toAmountText(money: Money): string {
	const digits = fractionDigits(money.currency);
	const magnitude = String(Math.abs(money.amount_minor)).padStart(digits + 1, '0');
	const sign = money.amount_minor < 0 ? '-' : '';
	return digits === 0
		? sign + magnitude
		: `${sign}${magnitude.slice(0, -digits)}.${magnitude.slice(-digits)}`;
}

const categoryLabels: Record<CostCategory, string> = {
	creator_fees: 'Creator fees',
	advertising: 'Advertising',
	production: 'Production',
	tools_and_services: 'Tools and services',
	events: 'Events',
	other: 'Other'
};

export const costCategories = Object.entries(categoryLabels).map(([value, label]) => ({
	value: value as CostCategory,
	label
}));

export function categoryLabel(category: CostCategory): string {
	return categoryLabels[category];
}

/** Something money can be planned for or charged to, with a readable name. */
export interface TargetOption {
	key: string;
	target: Target;
	label: string;
}

export function targetKey(target: Target): string {
	return `${target.kind}:${target.id}`;
}

/** Every brand, campaign and group, in tree order, named by their path. */
export function targetOptions(overview: BudgetOverview): TargetOption[] {
	const options: TargetOption[] = [];
	const add = (target: Target, label: string) => {
		options.push({ key: targetKey(target), target, label });
	};
	for (const brand of overview.brands) {
		add({ kind: 'brand', id: brand.id }, brand.name);
		for (const campaign of brand.campaigns) {
			add({ kind: 'campaign', id: campaign.id }, `${brand.name} / ${campaign.name}`);
			for (const group of campaign.groups) {
				add({ kind: 'group', id: group.id }, `${brand.name} / ${campaign.name} / ${group.name}`);
			}
		}
	}
	return options;
}
