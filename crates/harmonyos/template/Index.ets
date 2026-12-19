import { display, KeyboardAvoidMode, window } from '@kit.ArkUI';
import { NshSurface } from '@nsh/harmonyos';

@Entry
@Component
struct Index {
  private surface: NshSurface = new NshSurface(this.getUIContext());
  private host: window.Window = window.findWindow(this.getUIContext().getWindowName());
  private screen?: display.Display;
  private available?: display.Rect;
  @State private insets: Padding = {};

  // Some 2in1 systems report empty avoid areas even with a visible status bar.
  // Intersect the current window with the usable part of its own display.
  private updateInsets = (): void => {
    const ui = this.getUIContext();
    const bounds = this.host.getWindowProperties().windowRect;
    const area = this.available ?? bounds;
    const bars = this.host.getWindowAvoidArea(window.AvoidAreaType.TYPE_SYSTEM);
    const nav = this.host.getWindowAvoidArea(window.AvoidAreaType.TYPE_NAVIGATION_INDICATOR);
    const cutout = this.host.getWindowAvoidArea(window.AvoidAreaType.TYPE_CUTOUT);
    // A visible gesture indicator can have no reported rectangle on 2in1.
    // Keep one control row clear only when the surface reaches that edge.
    const atBottom = this.screen !== undefined && bounds.height + bounds.top === this.screen.height;
    const indicator = nav.visible && nav.bottomRect.height === 0 && atBottom ? ui.vp2px(28) : nav.bottomRect.height;
    this.insets = {
      top: ui.px2vp(Math.max(bars.topRect.height, cutout.topRect.height, area.top - bounds.top)),
      bottom: ui.px2vp(Math.max(bars.bottomRect.height, indicator, cutout.bottomRect.height,
        bounds.top + bounds.height - area.top - area.height)),
      left: ui.px2vp(Math.max(bars.leftRect.width, cutout.leftRect.width, area.left - bounds.left)),
      right: ui.px2vp(Math.max(bars.rightRect.width, cutout.rightRect.width,
        bounds.left + bounds.width - area.left - area.width))
    };
  };

  private onArea = (area: display.Rect): void => {
    this.available = area;
    this.updateInsets();
  };

  private onDisplay = (id: number): void => {
    this.screen?.off('availableAreaChange', this.onArea);
    const screen = display.getDisplayByIdSync(id);
    this.screen = screen;
    this.available = undefined;
    this.updateInsets();
    screen.on('availableAreaChange', this.onArea);
    screen.getAvailableArea().then((area: display.Rect) => {
      if (this.screen === screen && this.available === undefined) {
        this.onArea(area);
      }
    }).catch((error: Error) => console.warn('Display area unavailable', error.message));
  };

  aboutToAppear(): void {
    this.onDisplay(this.host.getWindowProperties().displayId ?? display.getDefaultDisplaySync().id);
    this.host.on('displayIdChange', this.onDisplay);
    this.host.on('windowRectChange', this.updateInsets);
    this.host.on('avoidAreaChange', this.updateInsets);
    this.getUIContext().setKeyboardAvoidMode(KeyboardAvoidMode.NONE);
    this.surface.runApp();
  }

  aboutToDisappear(): void {
    this.host.off('displayIdChange', this.onDisplay);
    this.host.off('windowRectChange', this.updateInsets);
    this.host.off('avoidAreaChange', this.updateInsets);
    this.screen?.off('availableAreaChange', this.onArea);
    this.screen = undefined;
    this.surface.dispose();
  }

  onBackPress(): boolean {
    return this.surface.onBackPress();
  }

  build() {
    Stack() {
      Column() {
        ContentSlot(this.surface.content)
      }
      .width('100%')
      .height('100%')
    }
    .padding(this.insets)
    .width('100%')
    .height('100%')
  }
}
