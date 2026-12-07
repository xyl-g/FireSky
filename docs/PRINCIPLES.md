# 火烧云预测原理（PRINCIPLES）

> 本文档解释 firesky 引擎"从数值模式到档位"的完整物理与算法链路。所有数字与
> 公式均取自 Rust 引擎源码（`engine/src/`，口径同步至 `v2.6.10` / Phase 5）。
>
> 公式以 LaTeX 书写，GitHub、VS Code、Obsidian、Typora 均可直接渲染。
> English version: [PRINCIPLES.en.md](PRINCIPLES.en.md)

## 0. 一句话原理

> 火烧云 = 「有一片朝昏时刻能被低角度太阳直接照到的云，且观测者看得见它」。

引擎用数值模式的云柱回答"云在哪、多厚、透不透"，用光线追踪回答"照不照得到、
看不看得到"，用经验曲线把物理量翻译成人能理解的档位。

## 1. 总体数据流

```
GFS 子集 (0.25°, 1h~3h) ─┐
EC 开放数据 (第二模式)   ─┼─► 云柱派生（三族云几何/透明度/深云风险）
CAMS 气溶胶 (11 层)      ─┘            │
                                       ▼
太阳几何（astral + 折射）──► 原生光线追踪（Rust）：太阳入射腿 + 观测者返程腿
                                       │
                                       ▼
                            经验评分层（锚点映射/窗口积分/响应曲线）──► 档位
```

- **事件窗**：锚定日落/日出时刻（astral 计算，再叠加太阳视半径与折射修正）。
  朝霞取偏移 $-75\ldots+20$ 分钟、晚霞取 $-20\ldots+75$ 分钟，每 5 分钟一步，
  各 20 步（`national_batch.py:123-124`）。
- **分析半径**：单点与区域统一 1000 km（`analysis_constants.py:20-21`）。这是数据
  包络，不是"每个云都参与评分"的承诺——可见性由光线追踪逐云解决。

## 2. 符号表

| 符号 | 含义 | 单位 |
|---|---|---|
| $A$ | 云量（模式给出的水平覆盖比例） | 1 |
| $o$ | 不透明度（云中光学厚度的相对代理） | 1 |
| $z_b, z_t$ | 云底 / 云顶海拔 | m |
| $\theta_s$ | 太阳几何仰角 | ° |
| $\theta_{\rm ill}$ | 受光仰角 $=\theta_s+\rho(\theta_s)+0.2667°$ | ° |
| $\tau_c$ | 云光学深度（沿光路积分） | 1 |
| $\tau_a$ | 气溶胶光学深度（沿光路积分） | 1 |
| $T$ | 透过率 $e^{-\tau}$ | 1 |
| $b$ | 可烧比例（几何可烧 × 自遮蔽透过） | 1 |
| $\iota$ | 入射腿 AOD 受光因子 | 1 |
| $c$ | 返程腿 AOD 对比度因子 | 1 |
| $m$ | 材质质量 $L_M/(2.5A_{\rm burn})$ | 1 |
| $q$ | 最终质量指数，值域 $[0, 2.5]$ | 1 |
| $R$ | 地球半径 $6371$ km（纯几何） | km |
| $R_{\rm eff}$ | 有效地球半径 $\tfrac{7}{6}R$ （仅视线仰角用） | km |

## 3. 数据层：从 GRIB 到"三族云"

### 3.1 模式量 → 云族

GFS 每个压层（200–925 hPa）给出云量（`tcc`/层云量）、凝结物（CLWMR/ICMR）、
相对湿度、温度、风。派生规则：

1. **族归属**：按压层压力划入高（ $p\le400$ hPa）/ 中（ $400\lt p\le700$ hPa）/
   低（ $p\gt 700$ hPa）三族（`national_batch.py:506-507`）。400 hPa 在存在上层强
   支持时改判为中云，避免把连续深厚云体误判成卷云（`national_batch.py:1906-1919`）。
2. **成员显著性**：族内峰值所在层必进几何；其余层需**同时**满足 $A\ge0.10$ 且
   $A\ge0.20\times$ 族峰值（`national_batch.py:2755-2770`）。薄的伴随层不进几何，
   只通过联合透明度起作用。
3. **甲板几何**：族内取包络，再与模式自带的层底/层顶**取并集**
   （`national_batch.py:2886-2907`）：

$$z_b=\min\left(\min_{i\in\mathcal M}z^{\rm lower}_{i}, z_b^{\rm model}\right), \qquad z_t=\max\left(\max_{i\in\mathcal M}z_{i}, z_t^{\rm model}\right)$$

   其中 $\mathcal M$ 是显著成员集合， $z^{\rm model}$ 缺字段时该分支退化为恒等；两个
   上界都已在各自的生成处被模式地形夹紧。取并集是保守方向：宁可多算一点阻挡，也
   不放过一层挡光的云。这是有意保留的契约：**两个实质甲板保留合并边界**，各自作为
   独立的阻挡证据
   （`test_contiguous_pressure_levels_count_once_as_one_cloud_deck`）。

4. **联合不透明度**：同一族内的多个甲板按串联透过率叠加，每个甲板取其显著成员的
   最大不透明度（`national_batch.py:2768-2777`）：
   $$o_{\rm fam}=1-\prod_{j\in{\rm decks}}\left(1-\max_{i\in j}o_i\right)$$

5. **深云风险**：跨族连续、且液/冰凝结物丰厚的对流砧状厚云单独量化为
   $r_{\rm deep}$ ，用于"太阳照不进去"的深云惩罚（`national_batch.py:1760-1830`）。

单层不透明度在具备气压、温度、层厚 $\Delta z$ 与液/冰凝结物时优先采用物理微物理光学厚度（`cloud::optics_with_microphysics`）：

$$\beta_{\rm ext}=\frac{3}{2}\rho(p,T)\left(\frac{q_{w,\rm in}}{\rho_w r_{{\rm eff},w}}+\frac{q_{i,\rm in}}{\rho_i r_{{\rm eff},i}}\right),\qquad \tau=\beta_{\rm ext}\Delta z$$

其中 $\rho(p,T)=p/(R_d T)$，$r_{{\rm eff},w}=10\,\mu\text{m}$，$r_{{\rm eff},i}=30\,\mu\text{m}$，并以固定云内增强因子保证不透明度随云量单调。同时通过 `RhReference` 将 ECMWF IFS 0°C 以下混合相/冰面相对湿度按饱和水汽压比换算至 GFS 液面 RH 基准，消除高空薄卷云的 EC/GFS 系统偏差。缺少凝结物字段时自动回退至相对湿度与云量混合代理：

$$o=\mathrm{clamp}_{01}\left(0.22 u_{\rm rh}+0.78 u_{\rm op}\right),\qquad u_{\rm rh}=\mathrm{clamp}_{01}\left(\frac{{\rm RH}_w-82}{16}\right)$$

$$u_{\rm op}=\mathrm{clamp}_{01}\left(0.35+0.65 u_{\rm cond}\right),\qquad u_{\rm cond}=\mathrm{clamp}_{01}\left(\frac{\log_{10}q_{c}+7}{3.5}\right)$$

### 3.2 云底几何：层间中点 + 模式边界高度

**被评分的原生路径**不使用固定层深表：

1. 压层中心高度 $z_i$ 由模式位势高度给出；层下界取与下一层的中点，并被模式地形
   夹紧（`national_batch.py:2845-2856`）：

$$z^{\rm lower}_{i}=\max\left(\frac{z_i+\max\left(z_{i+1}, z_{\rm surf}\right)}{2},  z_{\rm surf}\right)$$

   顶层没有下一层，回退到固定层深 $z_i-\Delta_i$ （`_LEVEL_DEPTH_M`，
   `national_batch.py:494-498`）。

2. 族包络优先采用 **GFS 自带的云层底/顶气压面**（`*CloudLayerBottom/Top`），按
   对数气压插值到几何高度（`national_batch.py:1092-1211`）：
   $$z(p)=z(p_a)+\left(z(p_b)-z(p_a)\right)\frac{\ln p-\ln p_a}{\ln p_b-\ln p_a}$$
   仅在缺字段时才回退到第 1 步的中点包络。

> **云底的两种口径，不可混用**：地面抬升凝结高度
> $z_b=z_{\rm surf}+125 {\rm m/K}\cdot(T-T_d)$ （`scoring.py:1150-1166`）只用于
> 剖面/横截面诊断（`assess_timestep`、`cross_section`、`cloudbase`）。
> 主评分链路的云底始终来自上面的模式边界与层间中点。

### 3.3 CAMS 气溶胶

- CAMS 等压面（1000–300 hPa，11 层）映射到**标准大气高度**
  $$h(p)=44330\left[1-\left(\frac{p}{1013.25}\right)^{0.1903}\right]\ {\rm m}$$
  即 $110.9\le h\le9165.4$ m（`aerosol.py:105-122`），再水平双线性到模式格点。
- **全柱归一化**：把 11 层原始消光剖面 $r(h)$ 缩放成受 AOD550 约束的消光系数
  （`national.rs:719-740`）：

$$\kappa(h)=\frac{{\rm AOD}_{550} r(h)}{\displaystyle\int_{h_0}^{h_{11}}r(h') {\rm d}h'} \times10^{3}\quad\left[{\rm km^{-1}}\right]$$

  归一化分母始终是**完整廓线**，不是地形以上的部分：高原观测者只保留自己头顶那段
  AOD 份额，地形以下的部分被丢弃，而不是把整柱 AOD 压进薄层放大数倍。
- **路径积分**：沿光路做梯形积分，节点长取三维间距
  $\Delta\ell=\sqrt{\Delta x^{2}+\Delta z^{2}}$ ：
  $$\tau_a=\int_\Gamma\kappa\left(h(\ell)\right){\rm d}\ell$$
  射线升到 20 km 以上即终止追踪（`national.rs:8583, 9215`）。
- 缓存 fail-closed：缺文件 / 不覆盖 / 缺层 → 明确报错，不虚构 AOD。

## 4. 光线追踪层（Rust，`native/src/national.rs`）

对每个观测点 × 每个五分钟步长追踪两条腿。两条腿的物理职责不同：

- **入射腿**回答"云底是否被太阳直接照到"；
- **返程腿**回答"这道已被照亮的云，在观测者眼中有多少对比度"——它不是第二次
  直射消光检验（`national.rs:249-252`）。

### 4.1 太阳入射腿（目标 → 太阳）

从目标云格沿**太阳方位、朝向太阳**前进，判断阳光能否到达该云底部。

**节点步长**（`national.rs:8438`）：

$$\Delta s=\mathrm{clamp}\left(0.25°\times111\ {\rm km}, 8, 35\right)=27.75\ {\rm km}$$

**射线高度**在目标点的局部切线框架中传播（`national.rs:8434-8437, 8546`）：

$$z(\ell)=z_b+\ell\tan\theta_{\rm loc}+\frac{\ell^{2}}{2R},\qquad \theta_{\rm loc}=\theta_{\rm ill}+\frac{d_t\cos\Delta{\rm az}}{R}$$

$d_t$ 是云目标到观测者的距离；曲率项用**纯几何** $R=6371$ km。 $7/6$ 有效半径
用于观察者视线的投影仰角与返程高度，不参与太阳光路。

**地影判据分两层，不要混淆**：

| 用途 | 判据 | 位置 |
|---|---|---|
| 域内地形（评分用） | 逐个遍历大圆路径跨过的最近邻地形格元，在格元区间内检查 $z_{\min}\le z_{\rm terrain}+25$ m | `solar_terrain_required_base_m` |
| 域外地球下界（评分用） | 离开气象域后，仍以 $\min(z_{\rm target\ terrain},0)+25$ m 检查参考地球面 | `solar_terrain_required_base_m` |
| 诊断用受光下界 | $z_{\min}=z_o+R\left(\sec\alpha-1\right),\ \alpha=\min\left(20°,-\theta_{\rm loc}\right)$ | `geometry.py:339-355` |

域内检查与云/气溶胶的固定步长采样独立，不跳过高纬度较窄的格元。射线高度是凸二次函数，
每段的最低点取顶点 $\ell_*=-R\tan\theta_{\rm loc}$ 在该区间内的截断位置，因此也能发现
两个采样点之间的触地。域内使用实际带符号地形，不拿目标山顶或海平面替代远处盆地。
域外未知地形只采用参考地球/盆地下界；云与气溶胶积分在第一次离开气象域时结束。

**逐节点云采样**给出阻挡度与光学深度增量（`national.rs:515, 558-565`）：

$$b_{\rm node}=\mathrm{clamp}_{01}\left(A o i \sigma\right),\qquad \Delta\tau_c=b_{\rm node}^{1.35} \frac{\Delta s}{140\ {\rm km}}$$

- $i$ 是射线与云层顶底的垂直相交因子，边界用软边过渡（高/中/低云分别
  450/300/180 m，`national.rs:8006-8010`）；
- $\sigma$ 是同层甲板的自遮蔽系数（§4.1.1）；
- 指数 $1.35$ 表达"半透明云不完全透一半光"的非线性。
- 每段按实际 $\Delta s=s_i-s_{i-1}$ 累计，末段不足标准步长时不补足；即使连续节点落入同一
  格元，也必须累计光学深度。只有甲板连通性和格元诊断计数按访问的新格元更新。

**峰值修正**（`national.rs:528, 547-555`）：

$$T_c=e^{-\tau_c}\left(1-0.72 b_{\max}\right)$$
即使积分 $\tau_c$ 不大，一个实心节点也要显著打折。这是对未解析最密段的经验亚格
修正，不是第二套物理光学厚度。

#### 4.1.1 目标甲板自遮蔽

观测者正盯着的甲板不该把它自己挡死。与目标同层且连通的格元，其阻挡度乘以随距离
线性衰减的系数（`national.rs:397-410`）：

$$\sigma(d)=\begin{cases} 0.20, & d\le60\ {\rm km}\\\\[2pt] 0.20+0.80 \dfrac{d-60}{150-60}, & 60 \lt d \lt 150\ {\rm km}\\\\[8pt] 1.00, & d\ge150\ {\rm km} \end{cases}$$

远处的同层云只是环境场，不是"目标自己的甲板"，所以回归全阻挡。

豁免要求甲板连通，且甲板本身不厚不密：

$$z_t-z_b\le6.5\ {\rm km},\qquad o\le0.60,\qquad r_{\rm deep} \lt 0.20$$

太阳角度由地心（ECEF）太阳单位向量在目标 `(target_lat, target_lon)` 局部 ENU 坐标系精确投影得到局部几何仰角与方位角（消除中高纬经线收敛横偏），再按目标局部几何仰角查 **US76 球面 Snell 折射表**（平滑覆盖 $-15°\ldots90°$，统一海平面上边缘 $-0.8333°$，消除原 NOAA `85°` 阶跃与 `92 m` 折点）求受光仰角。观测点与目标格元的水平距离与初始方位角统一采用精确球面 Haversine 公式。

在目标局部坐标中，光线相对云底的高度为
$h(x)=sx+x^2/(2R)$，其中 $s$ 是入射角正切。计算光线处于
$0\le h(x)\le z_t-z_b$ 的路径占比 $f$，目标云体透过率为
$T_{\rm body}=\exp(-2.4of)$；目标云体的参考弦长固定为 **25 km 物理尺度**（`TARGET_SELF_REFERENCE_LENGTH_KM`），消除网格分辨率依赖。主入射光路的气溶胶 550 nm 光学厚度同步应用默认 $\alpha=1.3$ 的 Ångström 550 → 630 nm 红光缩放（系数 $(550/630)^{1.3}\approx 0.8382$）。
深厚云的未解析自遮光项也计入同一入射光学深度，审计与评分共用该结果。

同层延伸甲板在距离 $d$ 内也用此几何计算路径占比 $f_d$，其有效系数为
$\sigma_{\rm eff}(d)=\sigma(d)+(1-\sigma(d))f_d$。
因此光线穿过云体时恢复完整阻挡，从云底以下入射时逐步获得豁免；
不再用观测点太阳角度是否跨过 0° 作整层开关。

连通判定带 **3 格迟滞**（`national.rs`）：硬清空（ $A\lt 0.02$ ）立即
断开，边缘值不连通需连续 3 格才判为断开，否则保持连通。

$$\text{connected}\leftarrow \begin{cases} \text{false}, & A \lt 0.02\\\\[2pt] \text{false}, & 3\ \text{consecutive misses}\\\\[2pt] \text{true}, & \text{otherwise} \end{cases}$$

单格的边缘值不会翻转状态，避免一次双线性抖动就让整块甲板的透过率跳变约 2.6 倍。

#### 4.1.2 风场平流（半拉格朗日 + RK2 中点风与中点纬度）

目标时刻的云从哪里来？对左右两个模式时刻各做一次风位移采样
（`national.rs`、`cross_section.rs`）：

$$\mathbf{x}_{1/2}=\mathbf{x}+\tfrac{1}{2}\Delta t \mathbf{u}\left(\mathbf{x}\right), \qquad \mathbf{x}'=\mathbf{x}+\Delta t \mathbf{u}\left(\mathbf{x}_{1/2}\right)$$

先用半步位置采样中点风，再用中点风配合中点纬度 $\cos\phi_{1/2}$ 做整步经向位移——这正是球面 RK2，在强切变与高纬度下显著降低轨迹偏差。位移出界一律钳制到网格边缘，平移后的入流边界保持可见，不再静默变晴空。

两时刻只有一侧有云时，线性混合会把整块甲板稀释成永久半透墙
（ $e^{-\tau/2}\ne\frac{1}{2}e^{-\tau}+\frac{1}{2}$ ），也抹掉了事件的时长。因此改用
**确定性 dither 二值选边**（`national.rs:5863-5892`）：

$$T=\begin{cases}T_{\rm right}, & w\ge\xi\\\\[2pt] T_{\rm left}, & w \lt \xi\end{cases}, \qquad \xi=\mathrm{frac}\left(\sin\left(127.1s+311.7\right)\times43758.5453\right)$$

$w$ 是按时间括号算出的权重， $s$ 是空间/时间种子。 $\xi$ 在格元间近似均匀分布，所以
集合平均仍等于线性混合，而单个格元保留完整甲板属性（含占空比）。

### 4.2 观测者返程腿（观测者 → 目标）

同一套光学积分，但从观测者高度出发（`national.rs:7040-7160`）：

1. 水平位置沿真实半径的大圆路径确定；返程视线高度与云投影统一采用
   $R_{\rm eff}=6371\times7/6$ km 的有效曲率近似：
   $$z(\ell)=z_o+(z_t-z_o)\ell/d-1000\ell(d-\ell)/(2R_{\rm eff})$$
   地形按大圆路径与最近邻格元边界的交点逐格遍历，检查每段两端及内部仰角极值，
   不依赖固定公里步长，因此不会漏掉高纬度较窄的经向格元。观测者所在格元以站点高度
   为锚点；远端地形保留 25 m 余量：
   $$z(\ell)\le z_{\rm terrain}+25\ {\rm m} \Longrightarrow \text{blocked}$$
2. 气溶胶光学深度沿用 §3.3 的路径积分，得到返程透过率与对比度响应。
   地形阻挡不再用无穷光学深度表示。云底被挡或低于观测者时，可见云体的诊断使用
   中心方位上、地形视界以上云段的高度中点作为代表视线；仅近侧边缘露出时改取该边缘
   可见云段的中点。该诊断不恢复云底可烧资格，低于站点的云底也不计入观察方向可烧面积。
   零气溶胶输入仍得到光学深度 0、透过率 1。前景云消光由 §4.3 的角度合成计算一次。
3. 可见投影按沿途最高地形仰角裁剪，保留山脊上方的云体。地形与云投影采用相同的
   视仰角公式，并保留上述 25 m 余量。云底视线被挡时，该云的观察方向可烧贡献为零；
   云顶可见不能代替云底受光与可见性判定。当前仍按格元中心方位采样地形，
   不表示已解析格元内部山峰或方位边缘的地形细节。

**观测能见度门槛**：近→远的天空合成给出能见度场，最终并成一个"地面天气门"
（`national.rs:10540-10547`）：

$$g_{\rm wx}=\min\Big(S\left(V; 1500, 8000\right),  1-S\left(P; 0.05, 1.0\right)\Big)$$

其中 $V$ 是最近格元能见度（m）， $P$ 是降水率（mm/h）， $S$ 是 smoothstep
（`national.rs:3474-3483`）。Python 侧再以 `MIN_OBSERVER_VISIBILITY_FOR_SCORE = 0.05`
（`forward_field_scoring.py:29`）整场否决：浓雾天直接输出"无明显火烧云"。

### 4.3 视角投影（立体角积分）

前方天空离散成 **36 方位 bin（±90°，5°/bin）× 90 仰角 bin（1°/bin）**
（`national.rs:173-190`）。仰角权重是精确球带积分：

$$w_e=\sin\left(e+1\right)°-\sin\left(e\right)°,\qquad \sum_{e=0}^{89}w_e=\sin90°=1$$

任一视角场 $X_{a,e}$ 的归约都是"方位平均 + 仰角加权"
（`angular_solid_angle_field`，`national.rs:3342-3347`）：

$$F=\frac{1}{36}\sum_{a=0}^{35}\sum_{e=0}^{89}w_e \mathrm{clamp}_{01}\left(X_{a,e}\right)$$

天空积分的 bin 0 严格覆盖 **0° 至 1°**。高海拔站点的几何视界裁剪按切距
$d_{\rm hor}=\sqrt{2 R_{\rm eff} z_o}$ 放开地平线以下负仰角云海；投影几何可保留到 −1.5°
的负仰角范围，但负仰角部分不折叠到 bin 0 去遮挡正仰角的云。

**由近及远、按族与距离去重的光学可见份额**（`cloud_compositor.rs`）。云的有效覆盖为
$\alpha_k=\mathrm{clamp}_{01}(A_k o_k)$，其中 $A_k$ 是云量，$o_k$ 是云内不透明度。
边界角元按投影的真实方位、仰角交集分割；同处一个 bin 但不相交的云不会互相遮挡。
同一云族在相邻云体尺度（$\Delta d\le 90$ km）内采用最大重叠；当两段云沿视线分离超过
90 km 时，按去相关长度 $L_0=80$ km 指数过渡到远距随机重叠：

$$C^{\rm fam}_{\rm next}=\gamma C_{\max}+(1-\gamma)C_{\rm rand},\qquad \gamma=\exp\!\left(-\frac{\max(\Delta d-90, 0)}{80}\right)$$

其中 $C_{\max}=\max(C^{\rm fam}_{\rm prev},\alpha_k)$，$C_{\rm rand}=1-(1-C^{\rm fam}_{\rm prev})(1-\alpha_k)$。
当该族覆盖已为 1 时，新增份额为 0。$v_k=\sum_r\omega_r\Delta V_{k,r}$ 是按子区域
面积占比 $\omega_r$ 积分后的角元可见份额。

前景云遮挡只在这里计算一次。云到观察者的路径另行计算地形阻挡与气溶胶消光，
不再重复叠加云消光；$b_k$ 仅表示入射受光和目标云自身遮光，前景损失不计入自遮光。
例如，覆盖一半的不透明低云让同一方向的中高云剩余 50%；全覆盖、不透明度 0.3
的低云让后方剩余 70%。可烧面积与各类负载都以 $v_k b_k$ 累加，再对所有角元归约：

$$A_{\rm burn}=F\left[\sum_k v_kb_k\right],\qquad L_M=2.5 F\left[\sum_k v_kb_k m_k\right],\qquad L_I=2.5 F\left[\sum_k v_kb_k m_k\iota_k\right],\qquad L=2.5 F\left[\sum_k v_kb_k m_k\iota_kc_k\right]$$

$F[\cdot]$ 即上面的立体角归约， $2.5$ 把归约结果放大到质量指数的量程（截顶 2.5），
$m_k$ 是云材质质量。

### 4.4 两条腿的感知响应

入射腿的物理量是 Beer-Lambert 透过率 $T=e^{-\tau_a}$ ，但**进分的不是透过率本身**，
而是一条标定过人眼/相机动态范围的分段响应（`national.rs:1503-1534`）：

$$\iota=\mathrm{PWL}_{\ln T}\Big(T;  \left(1/5000, 0\right),\left(1/1000, 0.15\right),\left(1/500, 0.35\right), \left(1/50, 0.85\right),\left(1/20, 1\right),\left(1, 1\right)\Big)$$

返程腿也不再乘一次直射消光，而是一条渐进对比度响应
（`national.rs:252, 1537-1558`）：

$$c=\mathrm{clamp}_{01}\left(T_{\rm ret}^{ 0.025}\cdot S\left(T_{\rm ret}; 1/5000, 1/1000\right)\right)$$

指数 $0.025$ 让普通 AOD 场景只损失 6–29%，而返程光低到千分之几时仍被门限抹平。

## 5. 经验评分层（Python，`forward_field_scoring.py`）

### 5.1 每步即时分（instant）

native 每步给出四个标量：可烧云量 $A_{\rm burn}$ 、材质负载 $L_M$ 、入射受光负载
$L_I$ 、总负载 $L$ 。三个因子可由负载比值反解，它们都是按 $v_kb_k$ 加权的天空均值
（`forward_field_scoring.py:475-510`）：

$$m=\mathrm{clamp}_{01}\left(\frac{L_M}{2.5 A_{\rm burn}}\right),\qquad \iota=\frac{L_I}{L_M},\qquad c=\frac{L}{L_I}$$

（分母为零时取 1。）随后是四级账本：

$$q_{\rm cov}=\mathrm{PWL}\left(A_{\rm burn}; \text{anchors}\right)$$

（锚点见 §5.3。）

$$f_m=\mathrm{clamp}_{01}\left(\frac{m}{0.72}\right)$$

$$\begin{aligned} L_1&=\max\left(0, q_{\rm cov}+q_{\rm cov}\left(f_m-1\right)\right)=q_{\rm cov}f_m\\ L_2&=\max\left(0, L_1+L_1\left(\iota-1\right)\right)=L_1\iota\\ L_3&=\max\left(0, L_2+L_2\left(c-1\right)\right)=L_2c \end{aligned}$$

$$\mathrm{pre}=\mathrm{clamp}_{0}^{2.5}\left(L_3\right) =\mathrm{clamp}_{0}^{2.5}\left(q_{\rm cov} f_m \iota c\right)$$

`0.72` 是材质参考质量 `MATERIAL_REFERENCE_QUALITY`（`forward_field_scoring.py:32`）：
材质刚好达标时不加不减，低于它按比例扣分。

> 逐项写成的 `base + base×(factor−1)` 与连乘等价，但保留了"每一级只调整一次"的
> 审计语义——诊断字段 $L_1,L_2,L_3$ 因此可以逐级反查是哪一环扣了分。

### 5.2 事件聚合：统一 20 分钟窗口

单步分不能直接平均——观测者能同时看到的是**一段连续窗口**，不是整场事件的碎片
总和。20 个五分钟样本各有梯形宽度 $\Delta_k$ （`forward_field_scoring.py:313-329`）：

$$\mathrm{pre}_{\rm event}=\left(\sum_k w_k \mathrm{pre}_k\right)f_D\left(D\right)$$

$$w_k=\frac{\left|\Delta_k\cap W^{\star}\right|}{\min\left(D, 20\right)},\qquad W^{\star}=\arg\max_{W}\sum_k\left|\Delta_k\cap W\right|\mathrm{pre}_k,\qquad D=\sum_k\Delta_k \mathbb{1}\left[\text{active}\right]$$

- 分母用 $\min\left(D,20\right)$ ，短单 run 事件因此精确退化为"活动期均值"；
- **单一公式，无分支**（`forward_field_scoring.py:1106-1182`）：碎片化事件跨
  20 分钟边界连续，事件强度在窗口边界不出现台阶跳变；
- 窗口可以跨 inactive 间隙（间隙贡献 0 积分），候选起点取全轴断点；
- 选中的 $w_k$ 会同时作用到锚点分与三个因子上，最后再统一做响应曲线；
- 时长因子是分段线性的饱和函数（`forward_field_scoring.py:1089-1104`）：

$$f_D\left(D\right)=\mathrm{PWL}\Big(D;  \left(0,0\right),\left(5,0.25\right),\left(10,0.50\right),\left(15,0.75\right), \left(20,1.00\right),\left(40,1.04\right),\left(70,1.07\right),\left(120,1.10\right)\Big)$$

时长饱和意味着引擎不鼓励"拖长尾"：20 分钟之后每翻倍时间只再多给几个百分点。

### 5.3 校准响应曲线与档位

最后一步只做一次单调凸变换（`forward_field_scoring.py:266-274`）：

$$q=\mathrm{clamp}_{0}^{2.5}\left(1.225 \mathrm{pre}^{ 1.2}\right)$$

指数 $1.2$ 放大中高段。饱和点
$\mathrm{pre}^{\star}=\left(2.5/1.225\right)^{1/1.2}=1.812$ 对应
$A_{\rm burn}\approx0.9124$ 。

云量锚点（`CLOUD_AMOUNT_SCORE_POINTS`，`forward_field_scoring.py:247-259`）：

| $A_{\rm burn}$ | 0 | 0.02 | 0.05 | 0.12 | 0.25 | 0.40 | 0.55 | 0.70 | 0.85 | 0.95 | 1.00 |
|---|---|---|---|---|---|---|---|---|---|---|---|
| $q_{\rm cov}$ | 0 | 0.02 | 0.05 | 0.20 | 0.40 | 0.60 | 0.80 | 1.00 | 1.50 | 2.00 | 2.50 |

档位阈值（`forecast_characteristics.py:12-27`）：

| $q$ | 档位 |
|---|---|
| $\lt 0.02$ | 无明显火烧云 |
| $\lt 0.05$ | 微微烧 |
| $\lt 0.20$ | 小烧 |
| $\lt 0.40$ | 小烧到中等烧 |
| $\lt 0.60$ | 中等烧 |
| $\lt 0.80$ | 中等烧到大烧 |
| $\lt 1.00$ | 不完美大烧 |
| $\lt 1.50$ | 典型大烧 |
| $\lt 2.00$ | 优质大烧 |
| $\ge2.00$ | 世纪大烧 |

另有**物理光谱云色**（`glow_spectrum.rs`：结合 5778 K Planck 黑体、US76 掠地折射、瑞利/气溶胶与 300 DU 平流层臭氧 Chappuis 500–700 nm 吸收带、晴空暮光散射及 5 量级对数-Reinhard 自适应曝光，使 `"紫红余晖"` 物理可达且 $e=-2°\ldots-3°$ 深暮光保持可读）、**16 方位云场雷达**（`cross_section.rs`：含 $R_{\rm eff}$ 视界地平线、内环径向地形遮挡与地影裁剪）、**时间窗诊断**与**趋势诊断**。

## 6. 实况 nowcast 原理

| 输入 | 反演 | 进分方式 |
|---|---|---|
| 向日葵 9 HSD（B07/B13/B15 分段足迹） | 静止轨道 VZA 临边变暗/水汽连续体修正（`140.7°E`）与像元尺度雅可比；B07/B13/B15 平流在 Planck 辐射空间双线性插值；多光谱云相 + GFS 垂直先验 → 云柱后验 | 观测点本地云柱直接进分；低云检出阈值见下方 $t_{\rm low}$ 式；聚合需 known 列 $\ge34\\%$ 检出 |
| 卫星运动 | 全图/分块 FFT 能量加权互相关 → 位移场（支持按 `lookup_time_utc` 相对 `latest` 定义 `age_minutes`） | `strong` 门： $r\ge0.35$ **且** 运动年龄 $\le40$ min； $0$ – $2$ h 全权外推， $2$ – $4$ h 按 $s=\frac{4-t}{2}$ 线性衰减， $\gt 4$ h 仅诊断 |
| 天气雷达（RainViewer） | 65 km 邻域 + 光路采样 | 采样权重 $\max\left(0.25,\frac{220-d}{100}\right)$ （ $d\le120$ km 时取 1）；对流顶棚见下 |

**低云检出阈值**（`satellite_cloud_column.py:3571`）：

$$t_{\rm low}=0.55+0.15 \mathrm{clamp}_{01}\left(\frac{z_{\rm terrain}-1500}{2000}\right)$$

**发布门与采样覆盖率**（`satellite.py` `calibrated_sample_coverage_ratio`）：
校准帧反演后，沿晕光方位的 150 个采样点逐一判可用（反演质量非 unknown
且 GFS 垂直先验命中；方位 ±1°、距离 ±5km 内视为同点）。**有可用采样即
发布**，覆盖率随结果披露（`calibrated_sample_coverage_ratio`，实况页
显示"采样覆盖率"）；仅当整视图无任何可用列（coverage = 0，数据缺口）
时 fail-closed。拂晓低仰角常出现部分样本模糊（29% 量级），此时结果照常
给出、模糊样本按 unknown 处理不参与评分。

**对流顶棚**（`service.py:1249-1252`）：

$$q_{\rm conv}=\mathrm{clamp}\Big(1-0.88 S\left(r_{\rm path}; 0.18, 0.72\right),  {\rm low}=0.12\Big)$$

$$\text{nowcast}=\min\left(q, 2.5\, q_{\rm conv}\right)$$

卫星来源缺帧时 fail-closed：不回退到模式评分。

## 7. 缓存与版本契约

- 算法版本 `2026.11.04.87`（`version.py:9`）；点缓存 v121（`web_server.py:3013`）、
  区域缓存 v125 与区域摘要 v55（`web_server.py:4285-4286`）、地图帧 v25
  （`map_frames.py:22`）。任何评分语义变化都必须 bump，旧缓存自然失效。
- 缓存 key = 全部影响结果的参数 + 算法/数据版本的 SHA256 前 24 位
  （`web_server.py:3089, 4531`）。

## 8. 已知边界（诚实清单）

- 模式水平分辨率 0.25°（约 27 km）：亚格云墙、云隙几何只能近似；
- CAMS 层高度目前仍以标准大气映射为主（逐层约 100 m 偏差），后续可按可用 NWP 位势高度替换；
- 双线性采样对"占空比"的时间/空间稀释已部分修正（dither / 边界钳制），但空间双线性的面积再平均仍是模式固有限制；
- `cloud::optics_with_microphysics` 已基于 $\beta_{\mathrm{ext}}\Delta z$ 与液面统一 RH 计算物理光学厚度，但在缺少凝结物字段的旧版/仅云量场（如 EC fraction-only）上仍自动回退到云量 + RH 相对代理；
- 入射腿曲率用纯几何 $R=6371$ km，折射由 US76 球面 Snell 查表按目标云局部几何仰角体现在受光仰角 $\theta_{\rm ill}$，视线仰角与视界切距统一采用 $R_{\rm eff}=\tfrac{7}{6}R$（`EFFECTIVE_VISUAL_EARTH_RADIUS_KM`）。二者不是同一个半径，改动时必须分开处理；
- 负载因子是各角元的加权均值，账本按因子连乘重组，相当于把"乘积的均值"近似为"均值的乘积"——当天空各处的云材质/气溶胶条件差异很大时，这是一种有意的平滑。
