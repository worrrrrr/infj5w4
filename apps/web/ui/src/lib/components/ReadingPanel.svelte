<script lang="ts">
	import { errorText, executeCommand, quoteArg, type ReadingResult } from '#lib/api.ts';
	import { CITIES } from '#lib/cities.ts';
	import { Button } from '@ui-sdk/svelte/button';
	import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from '@ui-sdk/svelte/collapsible';
	import {
		Combobox,
		ComboboxContent,
		ComboboxEmpty,
		ComboboxInput,
		ComboboxItem,
		ComboboxItemIndicator,
		ComboboxLabel,
		ComboboxList,
		ComboboxTrigger,
		createComboboxController
	} from '@ui-sdk/svelte/combobox';
	import { createDateInputController, DateInput } from '@ui-sdk/svelte/date-input';
	import { Field, FieldLabel } from '@ui-sdk/svelte/field';
	import {
		Select,
		SelectContent,
		SelectItem,
		SelectTrigger,
		SelectValue
	} from '@ui-sdk/svelte/select';
	import { Switch, SwitchThumb } from '@ui-sdk/svelte/switch';
	import { createTimeInputController, TimeInput } from '@ui-sdk/svelte/time-input';

	let { onrefresh }: { onrefresh?: () => Promise<void> | void } = $props();

	let readingDate = $state<string | null>('1992-08-08');
	let readingTime = $state<string | null>('16:49');
	let readingCity = $state('ยะลา');
	let readingGender = $state<string | null>('male');
	let readingHouseSystem = $state<string | null>('porphyry');
	let readingSolarTime = $state(false);
	let readingBusy = $state(false);
	let readingResult = $state<ReadingResult | null>(null);
	let readingError = $state<string | null>(null);
	const readingDateController = createDateInputController();
	const readingTimeController = createTimeInputController();
	const readingCityController = createComboboxController<string>();

	const genderItems = [
		{ value: 'male', label: 'ชาย' },
		{ value: 'female', label: 'หญิง' },
		{ value: 'none', label: 'ไม่ระบุ' }
	];
	const houseItems = [
		{ value: 'porphyry', label: 'Porphyry' },
		{ value: 'equal', label: 'Equal' },
		{ value: 'whole_sign', label: 'Whole Sign' }
	];

	function cityLabel(value: string): string {
		const city = CITIES.find((item) => item.th === value);
		return city ? `${city.th} (${city.en})` : value;
	}

	function onReadingDateValue(value: string | null): void {
		if (value) readingTimeController.focus();
	}

	function onReadingTimeValue(value: string | null): void {
		if (value) readingCityController.focus();
	}

	async function runReading(): Promise<void> {
		const date = readingDate?.trim() ?? '';
		const city = readingCity.trim();
		if (!date) {
			readingError = 'กรุณาเลือกวันเกิด';
			return;
		}
		if (!city) {
			readingError = 'กรุณาพิมพ์ชื่อจังหวัดหรือเมืองที่เกิด';
			return;
		}
		readingBusy = true;
		readingError = null;
		readingResult = null;
		try {
			const input: Record<string, unknown> = {
				date,
				time: readingTime || '12:00',
				city,
				house_system: readingHouseSystem ?? 'porphyry',
				solar_time: readingSolarTime
			};
			if (readingGender && readingGender !== 'none') input.gender = readingGender;
			const line = `run astro.reading ${quoteArg(JSON.stringify(input))}`;
			const response = await executeCommand(line);
			if (!response.ok) {
				readingError = response.output || 'อ่านดวงไม่สำเร็จ';
				return;
			}
			const task = response.data as { output?: ReadingResult } | null;
			const result = task?.output ?? (response.data as ReadingResult | null);
			if (!result || !Array.isArray(result.sections)) {
				readingError = 'ผลลัพธ์จาก astro.reading ไม่ถูกต้อง';
				return;
			}
			readingResult = result;
			await onrefresh?.();
		} catch (err) {
			readingError = errorText(err);
		} finally {
			readingBusy = false;
		}
	}
</script>

<section>
	<div class="card">
		<h2>ดูดวง / Detailed Reading</h2>
		<p class="muted small">
			กรอกแค่ <strong>วันเกิด · เวลาเกิด · เมืองที่เกิด</strong> — ระบบหาพิกัดและเวลาท้องถิ่นให้อัตโนมัติ
			(รองรับ 77 จังหวัดของไทยและเมืองใหญ่ทั่วโลก)
		</p>
		<form
			class="reading-form"
			onsubmit={(event) => {
				event.preventDefault();
				void runReading();
			}}
		>
			<div class="reading-grid">
				<Field>
					<FieldLabel>วันเกิด</FieldLabel>
					<DateInput
						bind:value={readingDate}
						controller={readingDateController}
						locale="th-TH"
						onValueChange={onReadingDateValue}
					/>
				</Field>
				<Field>
					<FieldLabel>เวลาเกิด</FieldLabel>
					<TimeInput
						bind:value={readingTime}
						controller={readingTimeController}
						hourCycle={24}
						onValueChange={onReadingTimeValue}
					/>
				</Field>
				<div class="reading-city">
					<Combobox
						bind:value={readingCity}
						controller={readingCityController}
						allowCustomValue
						autoHighlight="always"
						itemToLabel={cityLabel}
					>
						<div class="combobox-head">
							<ComboboxLabel>เมือง/จังหวัดที่เกิด</ComboboxLabel>
						</div>
						<div class="combobox-row">
							<ComboboxInput placeholder="ค้นหาเมือง เช่น ยะลา, Bangkok, Tokyo, London" />
							<ComboboxTrigger aria-label="แสดงรายการเมือง" />
						</div>
						<ComboboxContent>
							<ComboboxEmpty>ไม่พบเมืองในรายการ — พิมพ์ชื่อเมืองแล้วกด Enter ได้เลย</ComboboxEmpty>
							<ComboboxList>
								{#each CITIES as city (`${city.en}-${city.country}`)}
									<ComboboxItem
										value={city.th}
										label={`${city.th} (${city.en})`}
										keywords={[city.en, city.country]}
									>
										{city.th}
										<span class="muted small"> · {city.en}, {city.country}</span>
										<ComboboxItemIndicator />
									</ComboboxItem>
								{/each}
							</ComboboxList>
						</ComboboxContent>
					</Combobox>
				</div>
				<Field>
					<FieldLabel>เพศ</FieldLabel>
					<Select items={genderItems} bind:value={readingGender}>
						<SelectTrigger>
							<SelectValue />
						</SelectTrigger>
						<SelectContent>
							{#each genderItems as item (item.value)}
								<SelectItem value={item.value}>{item.label}</SelectItem>
							{/each}
						</SelectContent>
					</Select>
				</Field>
			</div>
			<div class="advanced">
				<Collapsible>
					<CollapsibleTrigger>ตัวเลือกเพิ่มเติม (ไม่จำเป็น)</CollapsibleTrigger>
					<CollapsiblePanel>
						<div class="advanced-grid">
							<Field>
								<FieldLabel>House system</FieldLabel>
								<Select items={houseItems} bind:value={readingHouseSystem}>
									<SelectTrigger>
										<SelectValue />
									</SelectTrigger>
									<SelectContent>
										{#each houseItems as item (item.value)}
											<SelectItem value={item.value}>{item.label}</SelectItem>
										{/each}
									</SelectContent>
								</Select>
							</Field>
							<Field>
								<div data-slot="stack">
									<FieldLabel>Solar time (BaZi)</FieldLabel>
								</div>
								<Switch bind:checked={readingSolarTime}>
									<SwitchThumb />
								</Switch>
							</Field>
						</div>
					</CollapsiblePanel>
				</Collapsible>
			</div>
			<div class="reading-actions">
				<Button type="submit" disabled={readingBusy}>
					{readingBusy ? 'กำลังคำนวณ...' : 'ทำนายดวง'}
				</Button>
				<span class="muted small">BaZi · Vedic · Western · Human Design</span>
			</div>
		</form>
		{#if readingError}
			<div class="banner-error" role="alert" style="margin-top: 10px">{readingError}</div>
		{/if}
	</div>

	{#if readingResult}
		<div class="card reading-hero">
			<h2>ภาพรวมดวงชะตา</h2>
			<pre>{readingResult.overview}</pre>
			<p class="muted small" style="margin-bottom: 0">
				UTC: {readingResult.utc} · {readingResult.location.city ?? 'ไม่ระบุเมือง'} · พิกัด
				{readingResult.location.latitude}, {readingResult.location.longitude}{readingResult.location.assumed
					? ' (สมมติ 0/0)'
					: ''}
			</p>
		</div>
		{#each readingResult.sections as section (section.system)}
			<div class="card reading-section {section.system}">
				<h2>{section.title}</h2>
				<p>{section.summary}</p>
				<ul class="plain">
					{#each section.details as detail, index (index)}
						<li>{detail}</li>
					{/each}
				</ul>
			</div>
		{/each}
	{/if}
</section>
