import { describe, expect, it } from "vitest";

import { ComponentPicker, WHEEL_STEP_PX, type PickPoint } from "./componentPick";
import type { PhysRect } from "./geometry";

const windowRect: PhysRect = { x: 0, y: 0, w: 400, h: 300 };
const toolbar: PhysRect = { x: 10, y: 30, w: 220, h: 80 };
const button: PhysRect = { x: 30, y: 40, w: 16, h: 16 };
const chain = [button, toolbar, windowRect];
const point: PickPoint = { x: 32, y: 42 };

/** 造一个已经拿到链、停在最深一层的 picker。 */
function pickerAt(p: PickPoint = point, rects: PhysRect[] = chain): ComponentPicker {
  const picker = new ComponentPicker();
  picker.reset(1);
  picker.notePointer(p);
  const token = picker.beginRequest(1, p);
  expect(token).not.toBeNull();
  expect(picker.accept(token as number, 1, p, rects)).toBe(true);
  return picker;
}

describe("ComponentPicker 默认层级", () => {
  it("拿到链后停在最深可选控件", () => {
    expect(pickerAt().current()).toEqual(button);
  });

  it("换会话后链清空", () => {
    const picker = pickerAt();
    picker.reset(2);
    expect(picker.current()).toBeNull();
  });
});

describe("ComponentPicker 滚轮切层", () => {
  it("连续上滚逐级到窗口且不越界", () => {
    const picker = pickerAt();
    expect(picker.wheelEvent(-120, 0)).toEqual(toolbar);
    expect(picker.wheelEvent(-120, 0)).toEqual(windowRect);
    expect(picker.wheelEvent(-120, 0)).toEqual(windowRect);
  });

  it("下滚原路返回且不越界", () => {
    const picker = pickerAt();
    picker.wheelEvent(-120, 0);
    picker.wheelEvent(-120, 0);
    expect(picker.current()).toEqual(windowRect);
    expect(picker.wheelEvent(120, 0)).toEqual(toolbar);
    expect(picker.wheelEvent(120, 0)).toEqual(button);
    expect(picker.wheelEvent(120, 0)).toEqual(button);
  });

  it("小像素滚动累积到一步才切层，不连跳多级", () => {
    const picker = pickerAt();
    expect(picker.wheelEvent(-(WHEEL_STEP_PX - 1), 0)).toBeNull();
    expect(picker.current()).toEqual(button);
    expect(picker.wheelEvent(-1, 0)).toEqual(toolbar);
    expect(picker.current()).toEqual(toolbar);
  });

  it("单个大事件也只切一层", () => {
    const picker = pickerAt();
    expect(picker.wheelEvent(-WHEEL_STEP_PX * 5, 0)).toEqual(toolbar);
  });

  it("行/页单位一次事件一层", () => {
    const picker = pickerAt();
    expect(picker.wheelEvent(-3, 1)).toEqual(toolbar);
  });

  it("反向滚动清空未满的累积", () => {
    const picker = pickerAt();
    picker.wheelEvent(-(WHEEL_STEP_PX - 1), 0);
    picker.wheelEvent(WHEEL_STEP_PX - 1, 0);
    expect(picker.current()).toEqual(button);
  });
});

describe("ComponentPicker 层级保持", () => {
  it("同一叶子内小幅移动保留已上滚的层级", () => {
    const picker = pickerAt();
    picker.wheelEvent(-120, 0);
    const moved: PickPoint = { x: 33, y: 43 };
    picker.notePointer(moved);
    const token = picker.beginRequest(1, moved) as number;
    expect(picker.accept(token, 1, moved, chain)).toBe(true);
    expect(picker.current()).toEqual(toolbar);
  });

  it("换到兄弟控件时回到最深一层", () => {
    const picker = pickerAt();
    picker.wheelEvent(-120, 0);
    const sibling: PickPoint = { x: 200, y: 60 };
    const siblingChain = [{ x: 190, y: 50, w: 40, h: 40 }, toolbar, windowRect];
    picker.notePointer(sibling);
    const token = picker.beginRequest(1, sibling) as number;
    expect(picker.accept(token, 1, sibling, siblingChain)).toBe(true);
    expect(picker.current()).toEqual(siblingChain[0]);
  });

  it("查询中上滚会在同一点的结果到达时从叶子兑现", () => {
    const picker = new ComponentPicker();
    picker.reset(1);
    picker.notePointer(point);
    const token = picker.beginRequest(1, point) as number;
    expect(picker.wheelEvent(-120, 0)).toBeNull();
    expect(picker.accept(token, 1, point, chain)).toBe(true);
    expect(picker.current()).toEqual(toolbar);
  });

  it("换了落点、新链还在飞时滚轮步数留给新链兑现", () => {
    const picker = pickerAt();
    // 指针移到另一个控件上，但显示中的链还是旧控件（button）的。
    const next: PickPoint = { x: 200, y: 200 };
    const nextDeep: PhysRect = { x: 150, y: 150, w: 100, h: 100 };
    picker.notePointer(next);
    const token = picker.beginRequest(1, next) as number;
    // 这一步不能施加到旧链上（会算出不含指针的框而被丢掉）。
    expect(picker.wheelEvent(-120, 0)).toBeNull();
    expect(picker.current()).toEqual(button);
    expect(picker.accept(token, 1, next, [nextDeep, windowRect])).toBe(true);
    // 从新链的叶子兑现：上滚一级到窗口。
    expect(picker.current()).toEqual(windowRect);
  });
});

describe("ComponentPicker 祖先回落", () => {
  it("指针移到同一容器的相邻控件时给祖先框而不是 null", () => {
    const picker = pickerAt();
    // 落在 toolbar(10,30,220,80) 里、button(30,40,16,16) 外。
    expect(picker.containing({ x: 100, y: 60 })).toEqual(toolbar);
    // 链上没有框包含这个点：交给窗口/显示器兜底。
    expect(picker.containing({ x: 500, y: 500 })).toBeNull();
  });

  it("从头开始找不会越过当前滚轮层级", () => {
    const picker = pickerAt();
    expect(picker.wheelEvent(-120, 0)).toEqual(toolbar);
    // 已经选到 toolbar，深层 button 不该再被当成悬停框。
    expect(picker.containing({ x: 100, y: 60 })).toEqual(toolbar);
    expect(picker.containing({ x: 32, y: 42 })).toEqual(toolbar);
  });
});

describe("ComponentPicker 过期回复", () => {
  it("指针已经移走时旧回复不能替换预览", () => {
    const picker = new ComponentPicker();
    picker.reset(1);
    picker.notePointer(point);
    const token = picker.beginRequest(1, point) as number;
    const next: PickPoint = { x: 200, y: 60 };
    picker.notePointer(next);
    expect(picker.accept(token, 1, point, chain)).toBe(false);
    expect(picker.current()).toBeNull();
  });

  it("指针还在回复的控件框里时，迟到结果照样生效", () => {
    const picker = pickerAt();
    // 指针已经动了，但仍在 button(30,40,16,16) 内部：这是移动中连续跟随的关键。
    picker.notePointer({ x: 34, y: 44 });
    const token = picker.beginRequest(1, point) as number;
    expect(picker.accept(token, 1, point, chain)).toBe(true);
    expect(picker.current()).toEqual(button);
  });

  it("指针移走后收到的空链也要立即生效，不能把旧控件框冻在屏幕上", () => {
    const picker = pickerAt();
    picker.notePointer({ x: 200, y: 60 });
    const token = picker.beginRequest(1, point) as number;
    expect(picker.accept(token, 1, point, [])).toBe(true);
    expect(picker.current()).toBeNull();
    expect(picker.deepest).toBeNull();
  });

  it("作废之后不知道指针在哪，滚轮不再拿旧链切层", () => {
    const picker = pickerAt();
    picker.invalidate();
    expect(picker.wheelEvent(-120, 0)).toBeNull();
    expect(picker.current()).toEqual(button);
  });

  it("旧回复落地不能清掉更新的请求的在途标记", () => {
    const picker = pickerAt();
    picker.notePointer(point);
    const stale = picker.beginRequest(1, point) as number;
    picker.invalidate();
    picker.notePointer(point);
    const fresh = picker.beginRequest(1, point) as number;
    expect(fresh).not.toBeNull();
    expect(picker.accept(stale, 1, point, chain)).toBe(false);
    // 旧回复被丢弃，但 `busy` 仍属于新请求：否则会重复发起原生查询、滚轮排队被跳过。
    expect(picker.busy).toBe(true);
    expect(picker.accept(fresh, 1, point, chain)).toBe(true);
    expect(picker.busy).toBe(false);
  });

  it("旧会话的回复被丢弃", () => {
    const picker = new ComponentPicker();
    picker.reset(1);
    picker.notePointer(point);
    const token = picker.beginRequest(1, point) as number;
    picker.reset(2);
    picker.notePointer(point);
    expect(picker.accept(token, 1, point, chain)).toBe(false);
    expect(picker.current()).toBeNull();
  });

  it("按下后（invalidate）的回复不能替换预览", () => {
    const picker = pickerAt();
    picker.notePointer(point);
    const token = picker.beginRequest(1, point) as number;
    picker.invalidate();
    expect(picker.accept(token, 1, point, chain)).toBe(false);
    expect(picker.current()).toEqual(button);
  });

  it("回复里的空链表示没有控件，保留空结果而不是旧链", () => {
    const picker = pickerAt();
    picker.notePointer(point);
    const token = picker.beginRequest(1, point) as number;
    expect(picker.accept(token, 1, point, [])).toBe(true);
    expect(picker.current()).toBeNull();
    // 没有细化到控件就不记住这个点，指针回来时允许重查（冷启动超时后不能永久整窗）。
    expect(picker.requestedAt(point)).toBe(false);
  });

  it("只拿到窗口框时同一点允许重查，拿到控件后不再重复查", () => {
    const picker = pickerAt();
    picker.notePointer(point);
    const token = picker.beginRequest(1, point) as number;
    expect(picker.accept(token, 1, point, [windowRect])).toBe(true);
    expect(picker.requestedAt(point)).toBe(false);

    const again = picker.beginRequest(1, point) as number;
    expect(picker.accept(again, 1, point, chain)).toBe(true);
    expect(picker.requestedAt(point)).toBe(true);
  });

  it("停稳细化时允许重查同一个坐标", () => {
    const picker = pickerAt();
    expect(picker.requestedAt(point)).toBe(true);
    picker.allowRequery();
    expect(picker.requestedAt(point)).toBe(false);
  });
});
