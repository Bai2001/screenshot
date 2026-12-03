import type { PhysRect } from "./geometry";

/** 指针所在的桌面物理像素点（已取整）。 */
export interface PickPoint {
  x: number;
  y: number;
}

/** 像素单位的滚轮累计到这么多 CSS 像素才切一层，避免触控板小幅滚动连跳。 */
export const WHEEL_STEP_PX = 40;

/** 结果迟到时最多兑现的待办步数：链再长也不会一口气跨过整条链。 */
const MAX_PENDING_STEPS = 32;

/** 两点是否是同一个物理像素。 */
export function samePickPoint(a: PickPoint | null, b: PickPoint | null): boolean {
  return Boolean(a && b && a.x === b.x && a.y === b.y);
}

function chainKey(rects: readonly PhysRect[]): string {
  return rects.map((rect) => `${rect.x},${rect.y},${rect.w},${rect.h}`).join("|");
}

/** 点是否落在这块框里（半开区间，与后端一致）。 */
function containsPoint(rect: PhysRect | null, point: PickPoint | null): boolean {
  if (!rect || !point) return false;
  return (
    point.x >= rect.x && point.x < rect.x + rect.w && point.y >= rect.y && point.y < rect.y + rect.h
  );
}

function clampIndex(value: number, length: number): number {
  if (length <= 0) return 0;
  return Math.min(length - 1, Math.max(0, value));
}

/**
 * 悬停控件链的切层状态。
 *
 * 后端每次返回「最深可选控件 → … → 窗口」的整条链；这里只负责：默认停在最深一层、
 * 滚轮在链内夹紧、同一叶子内小幅移动保留层级、换叶子重置，以及丢弃过期
 * （旧会话 / 旧指针 / 已按下）的异步结果。
 */
export class ComponentPicker {
  private seq = 0;
  private generation = 0;
  private pointer: PickPoint | null = null;
  private requested: PickPoint | null = null;
  private awaiting = false;
  private chain: PhysRect[] = [];
  private key = "";
  private index = 0;
  private pendingSteps = 0;
  private wheelPixels = 0;
  private wheelDir = 0;

  /** 新一轮抓屏：旧会话的状态与在途请求全部作废。 */
  reset(seq: number): void {
    this.seq = seq;
    this.generation += 1;
    this.pointer = null;
    this.requested = null;
    this.awaiting = false;
    this.chain = [];
    this.key = "";
    this.index = 0;
    this.pendingSteps = 0;
    this.wheelPixels = 0;
    this.wheelDir = 0;
  }

  /** 撤销待办并让旧回复失效（按下、离开、会话结束）；已显示的链保持不动。 */
  invalidate(): void {
    this.generation += 1;
    this.requested = null;
    this.pointer = null;
    this.awaiting = false;
    this.pendingSteps = 0;
    this.wheelPixels = 0;
    this.wheelDir = 0;
  }

  /** 是否还有一次查询没回来。 */
  get busy(): boolean {
    return this.awaiting;
  }

  /** 当前悬停矩形；链为空时返回 null。 */
  current(): PhysRect | null {
    return this.chain[this.index] ?? null;
  }

  /** 链里最深（原始）的控件框，用来判断指针是否还停在同一片控件里。 */
  get deepest(): PhysRect | null {
    return this.chain[0] ?? null;
  }

  /**
   * 链里从当前层级往浅处第一个包含该点的框。
   *
   * 指针从控件移到同一容器的相邻控件时，用它给出真实祖先框（如工具条），
   * 而不是在查询窗口里回落到整窗框闪一下。
   */
  containing(point: PickPoint): PhysRect | null {
    for (let i = this.index; i < this.chain.length; i += 1) {
      const rect = this.chain[i];
      if (rect && containsPoint(rect, point)) return rect;
    }
    return null;
  }

  /** 允许同一个坐标再查一次（停稳后细化、以及拿到空结果后的重试）。 */
  allowRequery(): void {
    this.requested = null;
  }

  /** 记录最新指针点，用于校验异步回复是否还对应现在的落点。 */
  notePointer(point: PickPoint): void {
    this.pointer = { x: point.x, y: point.y };
  }

  /** 这个点是否已经发起过查询（同坐标不重复打后端）。 */
  requestedAt(point: PickPoint): boolean {
    return samePickPoint(this.requested, point);
  }

  /** 登记一次请求，返回校验回复用的代次；会话不匹配返回 null。 */
  beginRequest(seq: number, point: PickPoint): number | null {
    if (seq !== this.seq) return null;
    this.generation += 1;
    this.requested = { x: point.x, y: point.y };
    this.awaiting = true;
    this.pendingSteps = 0;
    this.wheelPixels = 0;
    this.wheelDir = 0;
    return this.generation;
  }

  /** 应用后端结果；回复过期或已不对应当前指针时返回 false（调用方不得改动悬停框）。 */
  accept(token: number, seq: number, point: PickPoint, rects: readonly PhysRect[]): boolean {
    // 代次/会话不匹配的回复属于更早的请求；`awaiting` 此刻属于更新的请求，
    // 不能在这里清（清了 `busy` 会说谎，导致重复查询与滚轮排队被跳过）。
    if (token !== this.generation || seq !== this.seq) return false;
    this.awaiting = false;
    if (!samePickPoint(this.requested, point)) {
      // 落到旧点的回复不再有效，也别让它挡住这个点以后重新查询。
      this.requested = null;
      return false;
    }
    const next = rects.slice();
    const leaf = next[0] ?? null;
    // 移动中收到的结果：指针仍落在这块框里就照样有效（严格按像素相等会让拖过窗口时
    // 永远不更新预览）；空链表示这里没有控件，与具体像素无关，必须直接接受，
    // 否则旧控件框会一直冻在指针上，直到停稳才消掉。
    if (
      next.length > 0 &&
      !samePickPoint(this.pointer, point) &&
      !containsPoint(leaf, this.pointer)
    )
      return false;
    const key = chainKey(next);
    const sameLeaf = key === this.key;
    this.chain = next;
    this.key = key;
    if (!sameLeaf) {
      this.index = 0;
      this.wheelPixels = 0;
      this.wheelDir = 0;
    } else {
      this.index = clampIndex(this.index, next.length);
    }
    // 查询期间攒下的上滚步数在这里从叶子兑现。
    this.index = clampIndex(this.index + this.pendingSteps, next.length);
    this.pendingSteps = 0;
    // 只记住「真的细化到控件」的点：超时或冷启动时第一次访问 Chromium 会拿到空链，
    // 若同坐标被永久标记，用户把指针移开再回来也永远是整窗框。
    if (next.length <= 1) this.requested = null;
    return true;
  }

  /**
   * 处理一次纵向滚轮，返回新的当前矩形；没有切层时返回 null。
   * 上滚（`deltaY < 0`）向父级，下滚回子级，首尾钳位不循环。
   */
  wheelEvent(deltaY: number, deltaMode: number): PhysRect | null {
    if (!Number.isFinite(deltaY) || deltaY === 0) return null;
    const direction = deltaY < 0 ? 1 : -1;
    let step = 0;
    if (deltaMode !== 0) {
      // 行/页单位：一次事件就是一步。
      this.wheelPixels = 0;
      this.wheelDir = 0;
      step = direction;
    } else {
      if (this.wheelDir !== direction) {
        this.wheelPixels = 0;
        this.wheelDir = direction;
      }
      this.wheelPixels += Math.abs(deltaY);
      if (this.wheelPixels >= WHEEL_STEP_PX) {
        this.wheelPixels = 0;
        step = direction;
      }
    }
    if (step === 0) return null;
    // 不知道指针在哪（刚离开画布、刚按下作废）就别拿旧链切层。
    if (!this.pointer) return null;
    if (this.chain.length === 0) {
      // 还没有链：只要这一枪还在查，就把步子留到结果到达时从叶子兑现。
      if (this.awaiting) {
        this.pendingSteps = Math.max(
          -MAX_PENDING_STEPS,
          Math.min(MAX_PENDING_STEPS, this.pendingSteps + step),
        );
      }
      return null;
    }
    if (this.awaiting && !containsPoint(this.chain[0] ?? null, this.pointer)) {
      // 显示中的链还不属于当前指针（刚换落点、新链在飞）：这一步留到新链到达时兑现，
      // 否则会施加到旧链上、被 `applyHoverRect` 判成不含指针而丢掉。
      this.pendingSteps = Math.max(
        -MAX_PENDING_STEPS,
        Math.min(MAX_PENDING_STEPS, this.pendingSteps + step),
      );
      return null;
    }
    this.index = clampIndex(this.index + step, this.chain.length);
    return this.current();
  }
}
