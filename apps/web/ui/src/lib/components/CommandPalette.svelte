<script lang="ts">
	import { Dialog, DialogBackdrop, DialogContent, DialogTitle } from '@ui-sdk/svelte/dialog';
	import {
		Command,
		CommandEmpty,
		CommandGroup,
		CommandGroupLabel,
		CommandInput,
		CommandItem,
		CommandList
	} from '@ui-sdk/svelte/command';
	import { TABS, type SessionSummary } from '#lib/types.ts';

	let {
		open = $bindable(false),
		sessions,
		onaction
	}: {
		open?: boolean;
		sessions: SessionSummary[];
		onaction: (value: string) => void;
	} = $props();
</script>

<Dialog bind:open>
	<DialogBackdrop />
	<DialogContent class="palette-dialog">
		<DialogTitle class="palette-title">Command palette</DialogTitle>
		<Command onAction={onaction}>
			<div class="palette-input-row">
				<CommandInput aria-label="Search commands" placeholder="ค้นหา command, หน้า, session..." />
			</div>
			<CommandEmpty>ไม่พบรายการ</CommandEmpty>
			<CommandList>
				<CommandGroup>
					<CommandGroupLabel>ไปที่หน้า</CommandGroupLabel>
					{#each TABS as item (item.id)}
						<CommandItem value={`tab:${item.id}`} keywords={['go', item.label]}>{item.label}</CommandItem>
					{/each}
				</CommandGroup>
				<CommandGroup>
					<CommandGroupLabel>Actions</CommandGroupLabel>
					<CommandItem value="action:new-chat" keywords={['new', 'chat', 'session']}>เริ่มแชทใหม่</CommandItem>
					<CommandItem value="action:focus-composer" keywords={['focus', 'input']}>โฟกัสช่องแชท</CommandItem>
					<CommandItem value="action:refresh" keywords={['reload']}>Refresh ข้อมูลระบบ</CommandItem>
					<CommandItem value="action:toggle-panel" keywords={['sidebar', 'context']}>เปิด/ซ่อน Side panel</CommandItem>
				</CommandGroup>
				{#if sessions.length > 0}
					<CommandGroup>
						<CommandGroupLabel>Sessions</CommandGroupLabel>
						{#each sessions as session (session.id)}
							<CommandItem value={`session:${session.id}`} keywords={[session.id, session.title ?? '']}>
								{session.title || session.id}
							</CommandItem>
						{/each}
					</CommandGroup>
				{/if}
			</CommandList>
		</Command>
	</DialogContent>
</Dialog>
