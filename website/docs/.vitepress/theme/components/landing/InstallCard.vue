<script setup lang="ts">
import { computed, onMounted, ref, useId } from 'vue'
import CopyButton from '../CopyButton.vue'
import { useRovingTabs } from '../../composables/useRovingTabs'
import type { InstallMode, InstallOption } from './landing.data.mjs'

const props = defineProps<{ options: InstallOption[]; note?: boolean; firstRun?: string[] }>()

const id = useId()
const selected = ref(props.options[0].id)
const mode = ref<InstallMode>('human')
const option = computed(() => props.options.find((o) => o.id === selected.value)!)
const command = computed(() => option.value.commands[mode.value])
const projectCommands = computed(() => [option.value.pathCommand, ...(props.firstRun ?? [])])
const onTabKey = useRovingTabs((i) => { selected.value = props.options[i].id })

onMounted(() => {
  if (/Win/i.test(navigator.platform)) selected.value = 'win'
})
</script>

<template>
  <div class="install">
    <div class="install-controls">
      <div class="seg" role="group" aria-label="Install mode">
        <button type="button" :aria-pressed="mode === 'human'" @click="mode = 'human'">Guided</button>
        <button type="button" :aria-pressed="mode === 'agent'" @click="mode = 'agent'">Agent / CI</button>
      </div>
      <div class="seg" role="tablist" aria-label="Operating system" @keydown="onTabKey">
        <button
          v-for="o in options"
          :id="`${id}-${o.id}`"
          :key="o.id"
          type="button"
          role="tab"
          :aria-selected="o.id === selected"
          :aria-controls="`${id}-panel`"
          :tabindex="o.id === selected ? 0 : -1"
          @click="selected = o.id"
        >{{ o.label }}</button>
      </div>
    </div>
    <div :id="`${id}-panel`" class="cmd" role="tabpanel" :aria-labelledby="`${id}-${selected}`">
      <code>{{ command }}</code>
      <CopyButton :key="command" :text="command" label="Copy" action="Copy install command" />
    </div>
    <p class="install-note" aria-live="polite">
      {{ mode === 'human' ? 'Choose options in your terminal. Without a usable terminal, the installer uses defaults.' : 'Installs unattended with plain text status. No menus, arrow keys, or prompts.' }}
    </p>
    <p v-if="note" class="install-note">{{ option.note }}</p>
    <div v-if="firstRun" class="install-then">
      <div class="install-then-head">
        <p>Then create a project in this terminal</p>
        <CopyButton :key="selected" :text="projectCommands.join('\n')" action="Copy project commands" />
      </div>
      <pre class="steps"><template v-for="(line, i) in projectCommands" :key="line"><span class="pr" aria-hidden="true">{{ selected === 'win' ? 'PS> ' : '$ ' }}</span>{{ line }}{{ i < projectCommands.length - 1 ? '\n' : '' }}</template></pre>
    </div>
  </div>
</template>
