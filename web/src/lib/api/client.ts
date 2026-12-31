import type { LineCorrection } from './generated/LineCorrection.ts';
import type { TranscriptLine } from './generated/TranscriptLine.ts';
import type { ShortAcceptance } from './generated/ShortAcceptance.ts';
import type { Story } from './generated/Story';
import type { StoryInput } from './generated/StoryInput';
import type { ShortInput } from './generated/ShortInput.ts';
import type { AddedWorker } from './generated/AddedWorker';
import type { AdAccountSummary } from './generated/AdAccountSummary';
import type { AdBudgetChange } from './generated/AdBudgetChange';
import type { AdBudgetChangeInput } from './generated/AdBudgetChangeInput';
import type { AdCampaignLink } from './generated/AdCampaignLink';
import type { AdCampaignSummary } from './generated/AdCampaignSummary';
import type { Brand } from './generated/Brand';
import type { BrandTimeline } from './generated/BrandTimeline';
import type { ReleaseBoard } from './generated/ReleaseBoard';
import type { ReleaseInput } from './generated/ReleaseInput';
import type { Placement } from './generated/Placement';
import type { ScheduleProposal } from './generated/ScheduleProposal';
import type { BudgetLineInput } from './generated/BudgetLineInput';
import type { BudgetOverview } from './generated/BudgetOverview';
import type { BrandInput } from './generated/BrandInput';
import type { Campaign } from './generated/Campaign';
import type { CampaignDetail } from './generated/CampaignDetail';
import type { CampaignInput } from './generated/CampaignInput';
import type { Contract } from './generated/Contract';
import type { DiscordFiling } from './generated/DiscordFiling';
import type { DiscordPaste } from './generated/DiscordPaste';
import type { DiscordPersonInput } from './generated/DiscordPersonInput';
import type { DiscordServer } from './generated/DiscordServer';
import type { DiscordServersAndConversation } from './generated/DiscordServersAndConversation';
import type { PastePreview } from './generated/PastePreview';
import type { ContractBoard } from './generated/ContractBoard';
import type { ContractStreams } from './generated/ContractStreams';
import type { EvidenceClip } from './generated/EvidenceClip';
import type { FindingDecision } from './generated/FindingDecision';
import type { ContractInput } from './generated/ContractInput';
import type { DeliverableInput } from './generated/DeliverableInput';
import type { DiscoveryCriteria } from './generated/DiscoveryCriteria';
import type { DiscoveryCriteriaInput } from './generated/DiscoveryCriteriaInput';
import type { Suggestions } from './generated/Suggestions';
import type { YouTubeSuggestions } from './generated/YouTubeSuggestions';
import type { TwitchCategory } from './generated/TwitchCategory';
import type { GroupInput } from './generated/GroupInput';
import type { GuideInput } from './generated/GuideInput';
import type { FilmInput } from './generated/FilmInput';
import type { Graphic } from './generated/Graphic';
import type { PartInput } from './generated/PartInput';
import type { PartOrder } from './generated/PartOrder';
import type { PlanBoard } from './generated/PlanBoard';
import type { PlanInput } from './generated/PlanInput';
import type { MomentBoard } from './generated/MomentBoard';
import type { MomentDecision } from './generated/MomentDecision';
import type { NarratedInput } from './generated/NarratedInput';
import type { Narration } from './generated/Narration';
import type { NarrationInput } from './generated/NarrationInput';
import type { LedgerEntryInput } from './generated/LedgerEntryInput';
import type { TaskBoard } from './generated/TaskBoard';
import type { TaskInput } from './generated/TaskInput';
import type { Me } from './generated/Me';
import type { DraftsAndConversation } from './generated/DraftsAndConversation';
import type { Attention } from './generated/Attention';
import type { InboxItem } from './generated/InboxItem';
import type { MailboxSummary } from './generated/MailboxSummary';
import type { TwitchAccountSummary } from './generated/TwitchAccountSummary';
import type { WhisperDraft } from './generated/WhisperDraft';
import type { WhisperDraftInput } from './generated/WhisperDraftInput';
import type { WhispersAndConversation } from './generated/WhispersAndConversation';
import type { MailDraft } from './generated/MailDraft';
import type { MailDraftInput } from './generated/MailDraftInput';
import type { Message } from './generated/Message';
import type { MessageInput } from './generated/MessageInput';
import type { Party } from './generated/Party';
import type { PartyInput } from './generated/PartyInput';
import type { SearchHit } from './generated/SearchHit';
import type { SearchInput } from './generated/SearchInput';
import type { PartyStage } from './generated/PartyStage';
import type { PhaseInput } from './generated/PhaseInput';
import type { PhaseOrder } from './generated/PhaseOrder';
import type { SwitchOrganisation } from './generated/SwitchOrganisation';
import type { WorkerInput } from './generated/WorkerInput';
import type { WorkerSummary } from './generated/WorkerSummary';
import type { VideoSource } from './generated/VideoSource';
import type { TranscriptInput } from './generated/TranscriptInput';
import type { TranscriptPage } from './generated/TranscriptPage';
import type { CutBoard } from './generated/CutBoard';
import type { CutDecision } from './generated/CutDecision';
import type { CutInput } from './generated/CutInput';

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

function organisationPath(organisationId: string, path: string): string {
	return `/api/v1/organisations/${organisationId}${path}`;
}

export function listBrands(organisationId: string): Promise<Brand[]> {
	return sendJson('GET', organisationPath(organisationId, '/brands'));
}

export function createBrand(organisationId: string, input: BrandInput): Promise<Brand> {
	return sendJson('POST', organisationPath(organisationId, '/brands'), input);
}

export function updateBrand(organisationId: string, id: string, input: BrandInput): Promise<Brand> {
	return sendJson('PUT', organisationPath(organisationId, `/brands/${id}`), input);
}

export async function deleteBrand(organisationId: string, id: string): Promise<void> {
	await send(organisationPath(organisationId, `/brands/${id}`), { method: 'DELETE' });
}

export function listCampaigns(organisationId: string): Promise<Campaign[]> {
	return sendJson('GET', organisationPath(organisationId, '/campaigns'));
}

export function createCampaign(organisationId: string, input: CampaignInput): Promise<Campaign> {
	return sendJson('POST', organisationPath(organisationId, '/campaigns'), input);
}

export function updateCampaign(
	organisationId: string,
	id: string,
	input: CampaignInput
): Promise<Campaign> {
	return sendJson('PUT', organisationPath(organisationId, `/campaigns/${id}`), input);
}

export async function deleteCampaign(organisationId: string, id: string): Promise<void> {
	await send(organisationPath(organisationId, `/campaigns/${id}`), { method: 'DELETE' });
}

export function getCampaign(organisationId: string, id: string): Promise<CampaignDetail> {
	return sendJson('GET', organisationPath(organisationId, `/campaigns/${id}`));
}

export function createPhase(
	organisationId: string,
	campaignId: string,
	input: PhaseInput
): Promise<CampaignDetail> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/campaigns/${campaignId}/phases`),
		input
	);
}

export function updatePhase(
	organisationId: string,
	id: string,
	input: PhaseInput
): Promise<CampaignDetail> {
	return sendJson('PUT', organisationPath(organisationId, `/phases/${id}`), input);
}

export function deletePhase(organisationId: string, id: string): Promise<CampaignDetail> {
	return sendJson('DELETE', organisationPath(organisationId, `/phases/${id}`));
}

export function reorderPhases(
	organisationId: string,
	campaignId: string,
	phaseIds: string[]
): Promise<CampaignDetail> {
	const order: PhaseOrder = { phase_ids: phaseIds };
	return sendJson(
		'PUT',
		organisationPath(organisationId, `/campaigns/${campaignId}/phase-order`),
		order
	);
}

export function createGroup(
	organisationId: string,
	campaignId: string,
	input: GroupInput
): Promise<CampaignDetail> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/campaigns/${campaignId}/groups`),
		input
	);
}

export function updateGroup(
	organisationId: string,
	id: string,
	input: GroupInput
): Promise<CampaignDetail> {
	return sendJson('PUT', organisationPath(organisationId, `/groups/${id}`), input);
}

export function deleteGroup(organisationId: string, id: string): Promise<CampaignDetail> {
	return sendJson('DELETE', organisationPath(organisationId, `/groups/${id}`));
}

export function getBudget(organisationId: string): Promise<BudgetOverview> {
	return sendJson('GET', organisationPath(organisationId, '/budget'));
}

export function createBudgetLine(
	organisationId: string,
	input: BudgetLineInput
): Promise<BudgetOverview> {
	return sendJson('POST', organisationPath(organisationId, '/budget-lines'), input);
}

export function updateBudgetLine(
	organisationId: string,
	id: string,
	input: BudgetLineInput
): Promise<BudgetOverview> {
	return sendJson('PUT', organisationPath(organisationId, `/budget-lines/${id}`), input);
}

export function deleteBudgetLine(organisationId: string, id: string): Promise<BudgetOverview> {
	return sendJson('DELETE', organisationPath(organisationId, `/budget-lines/${id}`));
}

export function recordLedgerEntry(
	organisationId: string,
	input: LedgerEntryInput
): Promise<BudgetOverview> {
	return sendJson('POST', organisationPath(organisationId, '/ledger'), input);
}

export function getTasks(organisationId: string): Promise<TaskBoard> {
	return sendJson('GET', organisationPath(organisationId, '/tasks'));
}

export function createTask(organisationId: string, input: TaskInput): Promise<TaskBoard> {
	return sendJson('POST', organisationPath(organisationId, '/tasks'), input);
}

export function updateTask(
	organisationId: string,
	id: string,
	input: TaskInput
): Promise<TaskBoard> {
	return sendJson('PUT', organisationPath(organisationId, `/tasks/${id}`), input);
}

export function setTaskDone(organisationId: string, id: string, done: boolean): Promise<TaskBoard> {
	return sendJson('PUT', organisationPath(organisationId, `/tasks/${id}/done`), { done });
}

export function deleteTask(organisationId: string, id: string): Promise<TaskBoard> {
	return sendJson('DELETE', organisationPath(organisationId, `/tasks/${id}`));
}

export function getTimeline(organisationId: string, brandId: string): Promise<BrandTimeline> {
	return sendJson('GET', organisationPath(organisationId, `/brands/${brandId}/timeline`));
}

export function orderLane(
	organisationId: string,
	brandId: string,
	campaignIds: string[]
): Promise<BrandTimeline> {
	return sendJson('PUT', organisationPath(organisationId, `/brands/${brandId}/lane-order`), {
		campaign_ids: campaignIds
	});
}

export function moveCampaign(
	organisationId: string,
	id: string,
	startsOn: string
): Promise<BrandTimeline> {
	return sendJson('PUT', organisationPath(organisationId, `/campaigns/${id}/start`), {
		starts_on: startsOn
	});
}

export function pinCampaign(
	organisationId: string,
	id: string,
	pinned: boolean
): Promise<BrandTimeline> {
	return sendJson('PUT', organisationPath(organisationId, `/campaigns/${id}/pinned`), { pinned });
}

export function moveTask(organisationId: string, id: string, on: string): Promise<BrandTimeline> {
	return sendJson('PUT', organisationPath(organisationId, `/tasks/${id}/due-on`), { on });
}

export function pinTask(
	organisationId: string,
	id: string,
	pinned: boolean
): Promise<BrandTimeline> {
	return sendJson('PUT', organisationPath(organisationId, `/tasks/${id}/pinned`), { pinned });
}

export function moveRelease(
	organisationId: string,
	id: string,
	on: string
): Promise<BrandTimeline> {
	return sendJson('PUT', organisationPath(organisationId, `/releases/${id}/due-on`), { on });
}

export function pinRelease(
	organisationId: string,
	id: string,
	pinned: boolean
): Promise<BrandTimeline> {
	return sendJson('PUT', organisationPath(organisationId, `/releases/${id}/pinned`), { pinned });
}

export function getReleases(organisationId: string, campaignId: string): Promise<ReleaseBoard> {
	return sendJson('GET', organisationPath(organisationId, `/campaigns/${campaignId}/releases`));
}

export function createRelease(
	organisationId: string,
	campaignId: string,
	input: ReleaseInput
): Promise<ReleaseBoard> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/campaigns/${campaignId}/releases`),
		input
	);
}

export function updateRelease(
	organisationId: string,
	id: string,
	input: ReleaseInput
): Promise<ReleaseBoard> {
	return sendJson('PUT', organisationPath(organisationId, `/releases/${id}`), input);
}

export function proposeSchedule(
	organisationId: string,
	campaignId: string
): Promise<ScheduleProposal> {
	return sendJson(
		'GET',
		organisationPath(organisationId, `/campaigns/${campaignId}/schedule-proposal`)
	);
}

/** Places releases as proposed. */
export function takeSchedule(
	organisationId: string,
	campaignId: string,
	placements: Placement[]
): Promise<ReleaseBoard> {
	return sendJson('POST', organisationPath(organisationId, `/campaigns/${campaignId}/schedule`), {
		placements
	});
}

/** Notes where a release was published, or with null that it was not. */
export function publishRelease(
	organisationId: string,
	id: string,
	link: string | null
): Promise<ReleaseBoard> {
	return sendJson('PUT', organisationPath(organisationId, `/releases/${id}/publication`), { link });
}

export function deleteRelease(organisationId: string, id: string): Promise<ReleaseBoard> {
	return sendJson('DELETE', organisationPath(organisationId, `/releases/${id}`));
}

export function listParties(organisationId: string): Promise<Party[]> {
	return sendJson('GET', organisationPath(organisationId, '/parties'));
}

export function getParty(organisationId: string, id: string): Promise<Party> {
	return sendJson('GET', organisationPath(organisationId, `/parties/${id}`));
}

export function createParty(organisationId: string, input: PartyInput): Promise<Party> {
	return sendJson('POST', organisationPath(organisationId, '/parties'), input);
}

export function updateParty(organisationId: string, id: string, input: PartyInput): Promise<Party> {
	return sendJson('PUT', organisationPath(organisationId, `/parties/${id}`), input);
}

/** Searches the contacts and their conversations; best match first. */
export function searchContacts(organisationId: string, input: SearchInput): Promise<SearchHit[]> {
	return sendJson('POST', organisationPath(organisationId, '/contacts/search'), input);
}

export function setPartyStage(
	organisationId: string,
	id: string,
	stage: PartyStage
): Promise<Party[]> {
	return sendJson('PUT', organisationPath(organisationId, `/parties/${id}/pipeline-stage`), stage);
}

export async function deleteParty(organisationId: string, id: string): Promise<void> {
	await send(organisationPath(organisationId, `/parties/${id}`), { method: 'DELETE' });
}

export function getContracts(organisationId: string): Promise<ContractBoard> {
	return sendJson('GET', organisationPath(organisationId, '/contracts'));
}

export function getContractsOfParty(organisationId: string, partyId: string): Promise<Contract[]> {
	return sendJson('GET', organisationPath(organisationId, `/parties/${partyId}/contracts`));
}

export function createContract(
	organisationId: string,
	input: ContractInput
): Promise<ContractBoard> {
	return sendJson('POST', organisationPath(organisationId, '/contracts'), input);
}

export function updateContract(
	organisationId: string,
	id: string,
	input: ContractInput
): Promise<ContractBoard> {
	return sendJson('PUT', organisationPath(organisationId, `/contracts/${id}`), input);
}

export function deleteContract(organisationId: string, id: string): Promise<ContractBoard> {
	return sendJson('DELETE', organisationPath(organisationId, `/contracts/${id}`));
}

export function addDeliverable(
	organisationId: string,
	contractId: string,
	input: DeliverableInput
): Promise<ContractBoard> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/contracts/${contractId}/deliverables`),
		input
	);
}

export function updateDeliverable(
	organisationId: string,
	id: string,
	input: DeliverableInput
): Promise<ContractBoard> {
	return sendJson('PUT', organisationPath(organisationId, `/deliverables/${id}`), input);
}

export function deleteDeliverable(organisationId: string, id: string): Promise<ContractBoard> {
	return sendJson('DELETE', organisationPath(organisationId, `/deliverables/${id}`));
}

export function getMessages(organisationId: string, partyId: string): Promise<Message[]> {
	return sendJson('GET', organisationPath(organisationId, `/parties/${partyId}/messages`));
}

export function logMessage(
	organisationId: string,
	partyId: string,
	input: MessageInput
): Promise<Message[]> {
	return sendJson('POST', organisationPath(organisationId, `/parties/${partyId}/messages`), input);
}

export function previewDiscordPaste(
	organisationId: string,
	partyId: string,
	paste: DiscordPaste
): Promise<PastePreview> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/parties/${partyId}/discord-paste/preview`),
		paste
	);
}

export function fileDiscordPaste(
	organisationId: string,
	partyId: string,
	filing: DiscordFiling
): Promise<Message[]> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/parties/${partyId}/discord-paste`),
		filing
	);
}

export function getDiscordServers(
	organisationId: string,
	partyId: string
): Promise<DiscordServer[]> {
	return sendJson('GET', organisationPath(organisationId, `/parties/${partyId}/discord-servers`));
}

/** Says whether someone in a Discord server is one of the organisation's own. */
export function setDiscordPerson(
	organisationId: string,
	serverId: string,
	userId: string,
	input: DiscordPersonInput
): Promise<DiscordServersAndConversation> {
	return sendJson(
		'PUT',
		organisationPath(organisationId, `/discord-servers/${serverId}/people/${userId}`),
		input
	);
}

/** Takes the bot out of a Discord server and deletes what was read from it. */
export function disconnectDiscordServer(
	organisationId: string,
	serverId: string
): Promise<DiscordServersAndConversation> {
	return sendJson('DELETE', organisationPath(organisationId, `/discord-servers/${serverId}`));
}

export function deleteMessage(organisationId: string, id: string): Promise<Message[]> {
	return sendJson('DELETE', organisationPath(organisationId, `/messages/${id}`));
}

export function listMailboxes(organisationId: string): Promise<MailboxSummary[]> {
	return sendJson('GET', organisationPath(organisationId, '/mailboxes'));
}

export function getMailDrafts(organisationId: string, partyId: string): Promise<MailDraft[]> {
	return sendJson('GET', organisationPath(organisationId, `/parties/${partyId}/mail-drafts`));
}

export function createMailDraft(
	organisationId: string,
	partyId: string,
	input: MailDraftInput
): Promise<MailDraft[]> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/parties/${partyId}/mail-drafts`),
		input
	);
}

export function updateMailDraft(
	organisationId: string,
	id: string,
	input: MailDraftInput
): Promise<MailDraft[]> {
	return sendJson('PUT', organisationPath(organisationId, `/mail-drafts/${id}`), input);
}

export function deleteMailDraft(organisationId: string, id: string): Promise<MailDraft[]> {
	return sendJson('DELETE', organisationPath(organisationId, `/mail-drafts/${id}`));
}

/** Approves a draft, which sends it. */
export function sendMailDraft(organisationId: string, id: string): Promise<DraftsAndConversation> {
	return sendJson('POST', organisationPath(organisationId, `/mail-drafts/${id}/send`));
}

export function listTwitchAccounts(organisationId: string): Promise<TwitchAccountSummary[]> {
	return sendJson('GET', organisationPath(organisationId, '/twitch-accounts'));
}

export function getWhisperDrafts(organisationId: string, partyId: string): Promise<WhisperDraft[]> {
	return sendJson('GET', organisationPath(organisationId, `/parties/${partyId}/whisper-drafts`));
}

export function createWhisperDraft(
	organisationId: string,
	partyId: string,
	input: WhisperDraftInput
): Promise<WhisperDraft[]> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/parties/${partyId}/whisper-drafts`),
		input
	);
}

export function updateWhisperDraft(
	organisationId: string,
	id: string,
	input: WhisperDraftInput
): Promise<WhisperDraft[]> {
	return sendJson('PUT', organisationPath(organisationId, `/whisper-drafts/${id}`), input);
}

export function deleteWhisperDraft(organisationId: string, id: string): Promise<WhisperDraft[]> {
	return sendJson('DELETE', organisationPath(organisationId, `/whisper-drafts/${id}`));
}

/** Approves a whisper, which sends it. */
export function sendWhisperDraft(
	organisationId: string,
	id: string
): Promise<WhispersAndConversation> {
	return sendJson('POST', organisationPath(organisationId, `/whisper-drafts/${id}/send`));
}

/** Every draft of the organisation that awaits a decision, oldest first. */
export function getInbox(organisationId: string): Promise<InboxItem[]> {
	return sendJson('GET', organisationPath(organisationId, '/inbox'));
}

/** What needs attention in the organisation today. */
export function getAttention(organisationId: string): Promise<Attention> {
	return sendJson('GET', organisationPath(organisationId, '/attention'));
}

/** Sets a deliverable to what its streams propose; answers with what needs attention then. */
export function confirmDeliverableProposal(
	organisationId: string,
	deliverableId: string
): Promise<Attention> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/deliverables/${deliverableId}/confirm`)
	);
}

/** What a campaign group looks for when creators are discovered for it. */
export function getDiscoveryCriteria(
	organisationId: string,
	groupId: string
): Promise<DiscoveryCriteria> {
	return sendJson('GET', organisationPath(organisationId, `/groups/${groupId}/discovery`));
}

export function setDiscoveryCriteria(
	organisationId: string,
	groupId: string,
	input: DiscoveryCriteriaInput
): Promise<DiscoveryCriteria> {
	return sendJson('PUT', organisationPath(organisationId, `/groups/${groupId}/discovery`), input);
}

/** Twitch's categories whose names match the query. */
export function searchTwitchCategories(
	organisationId: string,
	query: string
): Promise<TwitchCategory[]> {
	const search = new URLSearchParams({ query });
	return sendJson('GET', organisationPath(organisationId, `/twitch-categories?${search}`));
}

/** The channels sampling found for a group, best fit first. */
export function getSuggestions(organisationId: string, groupId: string): Promise<Suggestions> {
	return sendJson('GET', organisationPath(organisationId, `/groups/${groupId}/suggestions`));
}

/** Leaves a channel out of a group's suggestions; returns them. */
export function dismissSuggestion(
	organisationId: string,
	groupId: string,
	channelId: string
): Promise<Suggestions> {
	return sendJson(
		'POST',
		organisationPath(
			organisationId,
			`/groups/${groupId}/suggestions/${encodeURIComponent(channelId)}/dismiss`
		)
	);
}

/** Makes a suggested channel a contact at stage lead; returns the suggestions. */
export function addSuggestionAsLead(
	organisationId: string,
	groupId: string,
	channelId: string
): Promise<Suggestions> {
	return sendJson(
		'POST',
		organisationPath(
			organisationId,
			`/groups/${groupId}/suggestions/${encodeURIComponent(channelId)}/lead`
		)
	);
}

/** The Twitch streams a contract's party made since it was signed, latest first. */
export function getContractStreams(
	organisationId: string,
	contractId: string
): Promise<ContractStreams> {
	return sendJson('GET', organisationPath(organisationId, `/contracts/${contractId}/streams`));
}

/** The YouTube channels a group's search terms found, best fit first. */
export function getYouTubeSuggestions(
	organisationId: string,
	groupId: string
): Promise<YouTubeSuggestions> {
	return sendJson(
		'GET',
		organisationPath(organisationId, `/groups/${groupId}/youtube-suggestions`)
	);
}

/** Leaves a YouTube channel out of a group's suggestions; returns them. */
export function dismissYouTubeSuggestion(
	organisationId: string,
	groupId: string,
	channelId: string
): Promise<YouTubeSuggestions> {
	return sendJson(
		'POST',
		organisationPath(
			organisationId,
			`/groups/${groupId}/youtube-suggestions/${encodeURIComponent(channelId)}/dismiss`
		)
	);
}

/** Makes a suggested YouTube channel a contact at stage lead; returns the suggestions. */
export function addYouTubeSuggestionAsLead(
	organisationId: string,
	groupId: string,
	channelId: string
): Promise<YouTubeSuggestions> {
	return sendJson(
		'POST',
		organisationPath(
			organisationId,
			`/groups/${groupId}/youtube-suggestions/${encodeURIComponent(channelId)}/lead`
		)
	);
}

/** The clips kept of a contract's evidence, each deliverable's in the order they were made. */
export function getContractClips(
	organisationId: string,
	contractId: string
): Promise<EvidenceClip[]> {
	return sendJson('GET', organisationPath(organisationId, `/contracts/${contractId}/clips`));
}

/** Where a kept clip's video is served. */
export function clipVideoUrl(organisationId: string, clipId: string): string {
	return organisationPath(organisationId, `/clips/${clipId}`);
}

/** Has a kept clip checked against its contract's terms; returns the contract's clips. */
export function checkClip(organisationId: string, clipId: string): Promise<EvidenceClip[]> {
	return sendJson('POST', organisationPath(organisationId, `/clips/${clipId}/check`));
}

/** Confirms or dismisses what a check found; returns the contract's clips. */
export function decideFinding(
	organisationId: string,
	findingId: string,
	decision: FindingDecision
): Promise<EvidenceClip[]> {
	return sendJson(
		'PUT',
		organisationPath(organisationId, `/clip-findings/${findingId}/decision`),
		decision
	);
}

/** Where a frame of a clip that a finding points at is served. */
export function clipFrameUrl(organisationId: string, clipId: string, atMs: number): string {
	return organisationPath(organisationId, `/clips/${clipId}/frame?at=${String(atMs)}`);
}

/** The organisation's connected ad accounts, by name. */
export function listAdAccounts(organisationId: string): Promise<AdAccountSummary[]> {
	return sendJson('GET', organisationPath(organisationId, '/ad-accounts'));
}

/** The ad campaigns of the connected accounts, and what each is charged to. */
export function listAdCampaigns(organisationId: string): Promise<AdCampaignSummary[]> {
	return sendJson('GET', organisationPath(organisationId, '/ad-campaigns'));
}

/** Charges an ad campaign's cost to part of the plan; returns the refreshed ad campaigns. */
export function linkAdCampaign(
	organisationId: string,
	adCampaignId: string,
	link: AdCampaignLink
): Promise<AdCampaignSummary[]> {
	return sendJson(
		'PUT',
		organisationPath(organisationId, `/ad-campaigns/${adCampaignId}/link`),
		link
	);
}

/** Charges an ad campaign's cost to nothing any more; returns the refreshed ad campaigns. */
export function unlinkAdCampaign(
	organisationId: string,
	adCampaignId: string
): Promise<AdCampaignSummary[]> {
	return sendJson('DELETE', organisationPath(organisationId, `/ad-campaigns/${adCampaignId}/link`));
}

/** The changes of ad campaigns' daily budgets that have not been made. */
export function listAdBudgetChanges(organisationId: string): Promise<AdBudgetChange[]> {
	return sendJson('GET', organisationPath(organisationId, '/ad-budget-changes'));
}

/** Proposes a daily budget for an ad campaign; it changes only once approved. */
export function proposeAdBudget(
	organisationId: string,
	adCampaignId: string,
	input: AdBudgetChangeInput
): Promise<AdBudgetChange[]> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/ad-campaigns/${adCampaignId}/budget-changes`),
		input
	);
}

/** Changes the ad campaign's budget at Google Ads. */
export function approveAdBudgetChange(
	organisationId: string,
	id: string
): Promise<AdBudgetChange[]> {
	return sendJson('POST', organisationPath(organisationId, `/ad-budget-changes/${id}/approve`));
}

export function deleteAdBudgetChange(
	organisationId: string,
	id: string
): Promise<AdBudgetChange[]> {
	return sendJson('DELETE', organisationPath(organisationId, `/ad-budget-changes/${id}`));
}

/** The organisation's video workers, by name. */
export function listWorkers(organisationId: string): Promise<WorkerSummary[]> {
	return sendJson('GET', organisationPath(organisationId, '/workers'));
}

/** Adds a worker; the answer holds its token, which is never shown again. */
export function addWorker(organisationId: string, input: WorkerInput): Promise<AddedWorker> {
	return sendJson('POST', organisationPath(organisationId, '/workers'), input);
}

export function removeWorker(organisationId: string, id: string): Promise<WorkerSummary[]> {
	return sendJson('DELETE', organisationPath(organisationId, `/workers/${id}`));
}

/** Asks a worker to look at the programs on its computer again. */
export function checkWorker(organisationId: string, id: string): Promise<WorkerSummary[]> {
	return sendJson('POST', organisationPath(organisationId, `/workers/${id}/check`));
}

/** The videos the organisation's workers registered, latest first. */
export function listVideoSources(organisationId: string): Promise<VideoSource[]> {
	return sendJson('GET', organisationPath(organisationId, '/video-sources'));
}

/** Forgets a video; the file on the worker's computer is not touched. */
export function deleteVideoSource(organisationId: string, id: string): Promise<VideoSource[]> {
	return sendJson('DELETE', organisationPath(organisationId, `/video-sources/${id}`));
}

/** Has the worker that has the video transcribe it; returns the videos. */
export function startTranscript(
	organisationId: string,
	videoId: string,
	input: TranscriptInput
): Promise<VideoSource[]> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/video-sources/${videoId}/transcript`),
		input
	);
}

/** What is said from a moment on, or only the lines that contain `search`. */
export function readTranscript(
	organisationId: string,
	videoId: string,
	fromMs: number,
	search: string
): Promise<TranscriptPage> {
	const query = new URLSearchParams({ from_ms: String(fromMs), search }).toString();
	return sendJson(
		'GET',
		organisationPath(organisationId, `/video-sources/${videoId}/transcript?${query}`)
	);
}

/** The lines of the transcript that are said in a cut. */
export function getCutLines(organisationId: string, cutId: string): Promise<TranscriptLine[]> {
	return sendJson('GET', organisationPath(organisationId, `/video-cuts/${cutId}/lines`));
}

/** Corrects a line of a video's transcript; returns it, or null when it was left empty. */
export function correctLine(
	organisationId: string,
	videoId: string,
	correction: LineCorrection
): Promise<TranscriptLine | null> {
	return sendJson(
		'PUT',
		organisationPath(organisationId, `/video-sources/${videoId}/transcript/line`),
		correction
	);
}

/** The parts of a video proposed as shorts, and the search for them. */
export function getCuts(organisationId: string, videoId: string): Promise<CutBoard> {
	return sendJson('GET', organisationPath(organisationId, `/video-sources/${videoId}/cuts`));
}

/** Has the video's transcript read for parts that work as shorts. */
export function searchCuts(organisationId: string, videoId: string): Promise<CutBoard> {
	return sendJson('POST', organisationPath(organisationId, `/video-sources/${videoId}/cuts`));
}

/** Changes a cut's title and ends; returns the cuts of its video. */
export function updateCut(
	organisationId: string,
	cutId: string,
	input: CutInput
): Promise<CutBoard> {
	return sendJson('PUT', organisationPath(organisationId, `/video-cuts/${cutId}`), input);
}

/** Approves or declines a cut, or takes either back; returns the cuts of its video. */
export function decideCut(
	organisationId: string,
	cutId: string,
	decision: CutDecision
): Promise<CutBoard> {
	return sendJson(
		'PUT',
		organisationPath(organisationId, `/video-cuts/${cutId}/decision`),
		decision
	);
}

/** The narrations of a video, in the order they were added. */
export function getNarrations(organisationId: string, videoId: string): Promise<Narration[]> {
	return sendJson('GET', organisationPath(organisationId, `/video-sources/${videoId}/narrations`));
}

/** Adds a narration to a video; returns the video's narrations. */
export function addNarration(
	organisationId: string,
	videoId: string,
	input: NarrationInput
): Promise<Narration[]> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/video-sources/${videoId}/narrations`),
		input
	);
}

/** Changes a narration; returns the video's narrations. */
export function updateNarration(
	organisationId: string,
	narrationId: string,
	input: NarrationInput
): Promise<Narration[]> {
	return sendJson('PUT', organisationPath(organisationId, `/narrations/${narrationId}`), input);
}

/** Has a narration's script read aloud; returns the video's narrations. */
export function askForGuide(
	organisationId: string,
	narrationId: string,
	input: GuideInput
): Promise<Narration[]> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/narrations/${narrationId}/guide`),
		input
	);
}

/** Where a narration's script read aloud is served. */
export function guideSoundUrl(organisationId: string, narrationId: string): string {
	return organisationPath(organisationId, `/narrations/${narrationId}/guide`);
}

/** Has the part a narration is spoken over made small, to record against. */
export function askForPreview(organisationId: string, narrationId: string): Promise<Narration[]> {
	return sendJson('POST', organisationPath(organisationId, `/narrations/${narrationId}/preview`));
}

/** Where a narration's preview is served. */
export function previewUrl(organisationId: string, previewId: string): string {
	return organisationPath(organisationId, `/narration-previews/${previewId}`);
}

export interface RecordedTake {
	sound: Blob;
	/** How far into the sound the video started. */
	offsetMs: number;
	/** The lines that were shown to be said. */
	script: string;
}

/** Saves a recording of a narration; returns the video's narrations. */
export async function addTake(
	organisationId: string,
	narrationId: string,
	take: RecordedTake
): Promise<Narration[]> {
	const form = new FormData();
	form.append('script', take.script);
	form.append('sound', take.sound);
	const path = `/narrations/${narrationId}/takes?offset_ms=${String(take.offsetMs)}`;
	const response = await send(organisationPath(organisationId, path), {
		method: 'POST',
		body: form
	});
	return (await response.json()) as Narration[];
}

/** Where a take is served. */
export function takeUrl(organisationId: string, takeId: string): string {
	return organisationPath(organisationId, `/narration-takes/${takeId}`);
}

/** Uses a take from now on; returns the video's narrations. */
export function chooseTake(organisationId: string, takeId: string): Promise<Narration[]> {
	return sendJson('PUT', organisationPath(organisationId, `/narration-takes/${takeId}/choice`));
}

/** Deletes a take; returns the video's narrations. */
export function deleteTake(organisationId: string, takeId: string): Promise<Narration[]> {
	return sendJson('DELETE', organisationPath(organisationId, `/narration-takes/${takeId}`));
}

/** Has the take that is used laid over its part of the video; returns the video's narrations. */
export function makeNarratedVideo(
	organisationId: string,
	narrationId: string,
	input: NarratedInput
): Promise<Narration[]> {
	return sendJson(
		'POST',
		organisationPath(organisationId, `/narrations/${narrationId}/video`),
		input
	);
}

/** Accepts a narrated video, or takes that back; returns the video's narrations. */
export function acceptNarratedVideo(
	organisationId: string,
	id: string,
	acceptance: ShortAcceptance
): Promise<Narration[]> {
	return sendJson(
		'PUT',
		organisationPath(organisationId, `/narrated-videos/${id}/acceptance`),
		acceptance
	);
}

/** The organisation's stories, latest first. */
export function listStories(organisationId: string): Promise<Story[]> {
	return sendJson('GET', organisationPath(organisationId, '/stories'));
}

/** Adds a story and has its videos gone through; returns the stories, that one first. */
export function addStory(organisationId: string, input: StoryInput): Promise<Story[]> {
	return sendJson('POST', organisationPath(organisationId, '/stories'), input);
}

export function updateStory(
	organisationId: string,
	storyId: string,
	input: StoryInput
): Promise<Story[]> {
	return sendJson('PUT', organisationPath(organisationId, `/stories/${storyId}`), input);
}

export function deleteStory(organisationId: string, storyId: string): Promise<Story[]> {
	return sendJson('DELETE', organisationPath(organisationId, `/stories/${storyId}`));
}

/** The moments noted in a story's footage. */
export function getMoments(organisationId: string, storyId: string): Promise<MomentBoard> {
	return sendJson('GET', organisationPath(organisationId, `/stories/${storyId}/moments`));
}

/** Has a story's footage gone through; returns its moments. */
export function searchMoments(organisationId: string, storyId: string): Promise<MomentBoard> {
	return sendJson('POST', organisationPath(organisationId, `/stories/${storyId}/moments`));
}

/** Strikes a moment out or takes that back; returns the story's moments. */
export function decideMoment(
	organisationId: string,
	momentId: string,
	decision: MomentDecision
): Promise<MomentBoard> {
	return sendJson(
		'PUT',
		organisationPath(organisationId, `/story-moments/${momentId}/decision`),
		decision
	);
}

/** A story's edit plan. */
export function getPlan(organisationId: string, storyId: string): Promise<PlanBoard> {
	return sendJson('GET', organisationPath(organisationId, `/stories/${storyId}/plan`));
}

/** Has a plan made, around the parts a member changed; returns the plan. */
export function planStory(
	organisationId: string,
	storyId: string,
	input: PlanInput
): Promise<PlanBoard> {
	return sendJson('POST', organisationPath(organisationId, `/stories/${storyId}/plan`), input);
}

/** Puts a story's parts in another order; returns its plan. */
export function reorderParts(
	organisationId: string,
	storyId: string,
	order: PartOrder
): Promise<PlanBoard> {
	return sendJson('PUT', organisationPath(organisationId, `/stories/${storyId}/plan/order`), order);
}

/** Adds a part at the end of a story; returns its plan. */
export function addPart(
	organisationId: string,
	storyId: string,
	input: PartInput
): Promise<PlanBoard> {
	return sendJson('POST', organisationPath(organisationId, `/stories/${storyId}/parts`), input);
}

/** Changes a part; returns its story's plan. */
export function updatePart(
	organisationId: string,
	partId: string,
	input: PartInput
): Promise<PlanBoard> {
	return sendJson('PUT', organisationPath(organisationId, `/story-parts/${partId}`), input);
}

/** Removes a part; returns its story's plan. */
export function deletePart(organisationId: string, partId: string): Promise<PlanBoard> {
	return sendJson('DELETE', organisationPath(organisationId, `/story-parts/${partId}`));
}

/** Has a story rendered from its plan; returns the plan. */
export function renderFilm(
	organisationId: string,
	storyId: string,
	input: FilmInput
): Promise<PlanBoard> {
	return sendJson('POST', organisationPath(organisationId, `/stories/${storyId}/film`), input);
}

/** Accepts a rendered story, or takes that back; returns its plan. */
export function acceptFilm(
	organisationId: string,
	id: string,
	acceptance: ShortAcceptance
): Promise<PlanBoard> {
	return sendJson(
		'PUT',
		organisationPath(organisationId, `/story-films/${id}/acceptance`),
		acceptance
	);
}

/** Where a graphic is served as it will look, or refused when it cannot be drawn. */
export function graphicUrl(organisationId: string, graphic: Graphic): string {
	return organisationPath(
		organisationId,
		`/graphic?of=${encodeURIComponent(JSON.stringify(graphic))}`
	);
}

/** Where a frame of a video that was looked at is served. */
export function videoFrameUrl(organisationId: string, videoId: string, atMs: number): string {
	return organisationPath(organisationId, `/video-sources/${videoId}/frame?at=${String(atMs)}`);
}

/** Tries again what could not be done with a story's videos; returns the stories. */
export function prepareStory(organisationId: string, storyId: string): Promise<Story[]> {
	return sendJson('POST', organisationPath(organisationId, `/stories/${storyId}/preparation`));
}

/** Deletes a narration; returns the video's narrations. */
export function deleteNarration(organisationId: string, narrationId: string): Promise<Narration[]> {
	return sendJson('DELETE', organisationPath(organisationId, `/narrations/${narrationId}`));
}

/** Where a cut's still frame is served; the moment lets a browser keep it. */
export function cutStillUrl(organisationId: string, cutId: string, atMs: number): string {
	return organisationPath(organisationId, `/video-cuts/${cutId}/still?at=${String(atMs)}`);
}

/** Has the stills the video's cuts lack taken again; returns the cuts. */
export function askForStills(organisationId: string, videoId: string): Promise<CutBoard> {
	return sendJson('POST', organisationPath(organisationId, `/video-sources/${videoId}/stills`));
}

/** Has an approved cut rendered, in place of the short it has; returns the cuts of its video. */
export function renderShort(
	organisationId: string,
	cutId: string,
	input: ShortInput
): Promise<CutBoard> {
	return sendJson('POST', organisationPath(organisationId, `/video-cuts/${cutId}/short`), input);
}

/** Accepts a rendered short, or takes that back; returns the cuts of its video. */
export function acceptShort(
	organisationId: string,
	shortId: string,
	acceptance: ShortAcceptance
): Promise<CutBoard> {
	return sendJson(
		'PUT',
		organisationPath(organisationId, `/video-shorts/${shortId}/acceptance`),
		acceptance
	);
}

/** Where a rendered short's video is served. */
export function shortUrl(organisationId: string, shortId: string): string {
	return organisationPath(organisationId, `/video-shorts/${shortId}`);
}
