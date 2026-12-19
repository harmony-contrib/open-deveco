import { UIAbility, Want } from '@kit.AbilityKit';
import { window } from '@kit.ArkUI';
import { onAbilityWant, onPrepareToTerminateAsync } from '@nsh/harmonyos';

export default class EntryAbility extends UIAbility {
  onCreate(want: Want): void {
    onAbilityWant(want, 'create');
  }

  onNewWant(want: Want): void {
    onAbilityWant(want, 'new-want');
  }

  onWindowStageCreate(stage: window.WindowStage): void {
    stage.loadContent('pages/Index');
  }

  onPrepareToTerminateAsync(): Promise<boolean> {
    return onPrepareToTerminateAsync();
  }
}
