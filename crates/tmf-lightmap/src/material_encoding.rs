//! Stadium Sunset/Night lightmap colour per material. The game's RGB atlases encode the same light
//! very differently per material (C15: grass about 205, road about 64), so one formula per mood
//! leaves large errors. Least-squares fits of `rgb = bias + sky·k_sky + sun·max(N·L, 0)·k_sun` over
//! our baked terms against the game's caches of Nadeo tracks (Sunset 8, Night 6; C15, B15, A07 held
//! out), only texels of meshes whose UV set matches the game's, ridge towards the fit over all
//! materials (used for materials not listed). Derived numbers, no game data. Generator:
//! `lightmap-bake` with `LM_BAKE_FIT`a.

#![allow(clippy::approx_constant)] // fitted numbers, some happen to be close to 1/pi

use crate::bake::Encoding;

/// Rows: bias, sky, sun·max(N·L, 0); columns R, G, B (0..1).
type Rgb = [[f32; 3]; 3];

pub(crate) const SUNSET_ALL: Rgb = [[0.300, 0.296, 0.296], [0.566, 0.556, 0.589], [0.180, -0.008, -0.206]];
pub(crate) const NIGHT_ALL: Rgb = [[0.422, 0.407, 0.392], [0.570, 0.566, 0.572], [-0.145, -0.146, -0.143]];

/// `(mood, material file stem lowercase without ".material.gbx", coefficients)`, sorted.
const RGB: &[(&str, &str, Rgb)] = &[
    ("night", "stadiumairship", [[0.295, 0.281, 0.257], [0.718, 0.704, 0.683], [-0.142, -0.143, -0.139]]),
    ("night", "stadiumcircuitlogo", [[0.418, 0.399, 0.364], [0.650, 0.643, 0.635], [-0.146, -0.147, -0.143]]),
    ("night", "stadiumcircuitscreen", [[0.380, 0.367, 0.342], [0.520, 0.516, 0.519], [-0.149, -0.150, -0.146]]),
    ("night", "stadiumcontrolauvent2", [[0.451, 0.439, 0.413], [0.701, 0.687, 0.668], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumcontrolauventalpha", [[0.139, 0.137, 0.127], [0.831, 0.802, 0.780], [-0.092, -0.092, -0.087]]),
    ("night", "stadiumcontrolglass", [[0.469, 0.454, 0.413], [0.445, 0.440, 0.431], [-0.058, -0.056, -0.048]]),
    ("night", "stadiumcontrolinterior", [[0.027, 0.026, 0.024], [0.558, 0.545, 0.526], [-0.083, -0.085, -0.083]]),
    ("night", "stadiumcontrollogos", [[0.508, 0.500, 0.472], [0.654, 0.650, 0.650], [-0.121, -0.120, -0.115]]),
    ("night", "stadiumcontrolscreen2x1", [[0.221, 0.208, 0.194], [0.417, 0.414, 0.407], [-0.057, -0.054, -0.051]]),
    ("night", "stadiumcontrolstands", [[0.342, 0.331, 0.312], [0.615, 0.589, 0.567], [-0.135, -0.136, -0.132]]),
    ("night", "stadiumcontrolstands2", [[0.037, 0.037, 0.034], [0.838, 0.803, 0.765], [-0.055, -0.056, -0.052]]),
    ("night", "stadiumdirtpubnvidiaworldcup", [[0.467, 0.450, 0.428], [0.542, 0.538, 0.546], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumdirtroad", [[0.502, 0.489, 0.474], [0.384, 0.381, 0.386], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumdirttoroad", [[0.499, 0.480, 0.465], [0.473, 0.470, 0.475], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumfabric", [[0.831, 0.811, 0.764], [0.195, 0.187, 0.191], [-0.065, -0.063, -0.054]]),
    ("night", "stadiumfabricauvent2", [[0.165, 0.158, 0.144], [1.013, 0.985, 0.944], [-0.145, -0.146, -0.142]]),
    ("night", "stadiumfabricauventalpha", [[0.354, 0.343, 0.325], [0.571, 0.567, 0.572], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumfabricborderrubber", [[0.288, 0.277, 0.254], [0.691, 0.679, 0.663], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumfabricfloornoocc", [[0.762, 0.756, 0.742], [0.575, 0.573, 0.579], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumfabricplatformfloor", [[0.342, 0.328, 0.301], [0.565, 0.561, 0.566], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumfabricpool", [[0.433, 0.421, 0.405], [0.510, 0.503, 0.503], [-0.145, -0.146, -0.142]]),
    ("night", "stadiumfabricstands", [[0.136, 0.130, 0.120], [0.603, 0.595, 0.594], [-0.144, -0.145, -0.142]]),
    ("night", "stadiumfabricstands2", [[0.152, 0.146, 0.135], [0.787, 0.772, 0.753], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumfabricstructure", [[0.109, 0.105, 0.099], [0.565, 0.561, 0.567], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumfan", [[0.316, 0.306, 0.287], [0.510, 0.507, 0.512], [-0.145, -0.146, -0.142]]),
    ("night", "stadiumgrass", [[0.413, 0.392, 0.386], [0.517, 0.507, 0.501], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumgrass9m", [[0.448, 0.423, 0.420], [0.554, 0.563, 0.557], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumgrassocc", [[0.383, 0.364, 0.354], [0.491, 0.479, 0.480], [-0.145, -0.146, -0.143]]),
    ("night", "stadiuminflatable", [[0.460, 0.453, 0.409], [0.625, 0.603, 0.580], [-0.238, -0.243, -0.200]]),
    ("night", "stadiuminflatable2", [[0.385, 0.373, 0.350], [0.569, 0.565, 0.570], [-0.145, -0.146, -0.143]]),
    ("night", "stadiuminflatablecastle", [[0.378, 0.366, 0.339], [0.574, 0.570, 0.576], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumpillar", [[0.359, 0.345, 0.317], [0.809, 0.794, 0.770], [-0.089, -0.088, -0.077]]),
    ("night", "stadiumplatform", [[0.169, 0.165, 0.151], [0.599, 0.575, 0.563], [-0.146, -0.147, -0.143]]),
    ("night", "stadiumplatformfabricunderwater", [[0.772, 0.746, 0.720], [0.558, 0.555, 0.560], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumplatformpillar", [[0.171, 0.163, 0.146], [0.610, 0.586, 0.564], [0.055, 0.055, 0.087]]),
    ("night", "stadiumplatformroadborder", [[0.662, 0.635, 0.610], [0.245, 0.243, 0.245], [-0.102, -0.099, -0.093]]),
    ("night", "stadiumplatformroaddetails", [[0.085, 0.083, 0.077], [0.572, 0.568, 0.573], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumplatformsoundsystem", [[0.366, 0.351, 0.319], [0.554, 0.550, 0.549], [-0.146, -0.147, -0.143]]),
    ("night", "stadiumplatformspots", [[0.404, 0.389, 0.365], [0.621, 0.611, 0.606], [-0.138, -0.139, -0.135]]),
    ("night", "stadiumplatformstands2", [[0.232, 0.221, 0.208], [0.710, 0.689, 0.687], [-0.031, -0.029, -0.025]]),
    ("night", "stadiumplatformstructuregeneric", [[0.130, 0.126, 0.120], [0.546, 0.544, 0.550], [-0.168, -0.168, -0.164]]),
    ("night", "stadiumracesignsrubber", [[0.477, 0.464, 0.433], [0.534, 0.530, 0.532], [-0.145, -0.146, -0.142]]),
    ("night", "stadiumroad", [[0.406, 0.401, 0.366], [0.375, 0.350, 0.351], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumroadbordermetal", [[0.231, 0.224, 0.205], [0.659, 0.637, 0.618], [-0.088, -0.089, -0.087]]),
    ("night", "stadiumroadborderrubber", [[0.382, 0.366, 0.334], [0.464, 0.452, 0.451], [-0.146, -0.147, -0.142]]),
    ("night", "stadiumroadcircuitborder", [[0.264, 0.252, 0.237], [0.545, 0.534, 0.527], [-0.144, -0.145, -0.141]]),
    ("night", "stadiumroaddetails", [[0.111, 0.107, 0.098], [0.485, 0.477, 0.472], [-0.113, -0.115, -0.112]]),
    ("night", "stadiumroadgrid", [[0.190, 0.183, 0.164], [0.510, 0.492, 0.487], [-0.140, -0.142, -0.139]]),
    ("night", "stadiumroadturbo", [[0.208, 0.193, 0.178], [0.476, 0.466, 0.463], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumscreen2x1", [[0.833, 0.815, 0.775], [0.577, 0.573, 0.578], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumscreen8x1a", [[0.430, 0.412, 0.382], [0.454, 0.449, 0.447], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumscreen8x1b", [[0.476, 0.453, 0.438], [0.661, 0.652, 0.656], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumscreen8x1d", [[0.583, 0.563, 0.547], [0.631, 0.626, 0.631], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumsculptgrassocc", [[0.318, 0.299, 0.290], [0.621, 0.605, 0.587], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumstartsign", [[0.388, 0.392, 0.367], [0.560, 0.554, 0.557], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumstructurealpha", [[0.250, 0.240, 0.228], [0.564, 0.561, 0.565], [-0.139, -0.140, -0.137]]),
    ("night", "stadiumturboalpha", [[0.437, 0.426, 0.399], [0.576, 0.572, 0.573], [-0.143, -0.144, -0.140]]),
    ("night", "stadiumturbospots", [[0.378, 0.367, 0.342], [0.497, 0.491, 0.490], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumturbostands2", [[0.388, 0.371, 0.344], [0.619, 0.613, 0.605], [-0.074, -0.073, -0.068]]),
    ("night", "stadiumwarpauvent", [[0.609, 0.606, 0.603], [0.654, 0.652, 0.660], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumwarpauvent2", [[0.648, 0.644, 0.641], [0.617, 0.614, 0.623], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumwarpglass", [[0.549, 0.540, 0.527], [0.589, 0.587, 0.594], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumwarpgrass", [[0.606, 0.602, 0.602], [0.659, 0.656, 0.667], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumwarpgrassprelightgen", [[0.882, 0.866, 0.842], [0.500, 0.518, 0.538], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumwarpparking", [[0.702, 0.701, 0.698], [0.579, 0.578, 0.587], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumwarpparvis", [[0.668, 0.663, 0.657], [0.631, 0.630, 0.639], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumwarppub8x1i", [[0.471, 0.468, 0.463], [0.622, 0.620, 0.627], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumwarproute", [[0.636, 0.630, 0.628], [0.520, 0.515, 0.527], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumwarpspots", [[0.468, 0.451, 0.428], [0.551, 0.547, 0.548], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumwarpspotsglow", [[0.471, 0.452, 0.430], [0.481, 0.476, 0.485], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumwarpstands", [[0.729, 0.723, 0.716], [0.617, 0.615, 0.624], [-0.145, -0.146, -0.143]]),
    ("night", "stadiumwarpstands2", [[0.400, 0.392, 0.383], [0.573, 0.571, 0.578], [-0.145, -0.146, -0.143]]),
    ("sunset", "stadiumairship", [[-0.001, -0.012, -0.019], [0.277, 0.279, 0.272], [0.734, 0.539, 0.255]]),
    ("sunset", "stadiumcontrolauvent", [[0.088, 0.087, 0.087], [0.565, 0.555, 0.589], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumcontrolauvent2", [[0.137, 0.126, 0.107], [0.344, 0.367, 0.388], [0.722, 0.524, 0.322]]),
    ("sunset", "stadiumcontrolauventalpha", [[0.035, 0.032, 0.024], [0.494, 0.478, 0.473], [0.350, 0.146, -0.058]]),
    ("sunset", "stadiumcontrolglass", [[0.125, 0.115, 0.084], [0.336, 0.338, 0.366], [0.395, 0.187, -0.001]]),
    ("sunset", "stadiumcontrolinterior", [[0.015, 0.016, 0.014], [0.305, 0.292, 0.278], [0.023, -0.035, -0.090]]),
    ("sunset", "stadiumcontrollogos", [[0.113, 0.113, 0.088], [0.502, 0.483, 0.499], [0.282, 0.061, -0.152]]),
    ("sunset", "stadiumcontrolscreen2x1", [[-0.047, -0.052, -0.070], [0.380, 0.366, 0.382], [0.178, -0.010, -0.208]]),
    ("sunset", "stadiumcontrolstands", [[0.118, 0.114, 0.102], [0.338, 0.332, 0.312], [0.364, 0.233, 0.092]]),
    ("sunset", "stadiumcontrolstands2", [[0.007, 0.007, 0.006], [0.393, 0.378, 0.345], [0.067, 0.006, -0.050]]),
    ("sunset", "stadiumdirtborder", [[0.299, 0.311, 0.345], [0.567, 0.564, 0.607], [0.171, 0.020, -0.135]]),
    ("sunset", "stadiumdirtpubnvidiaworldcup", [[0.208, 0.198, 0.200], [0.450, 0.454, 0.501], [0.169, 0.037, -0.098]]),
    ("sunset", "stadiumdirtroad", [[0.426, 0.422, 0.454], [0.190, 0.186, 0.212], [0.197, 0.009, -0.188]]),
    ("sunset", "stadiumdirttoroad", [[0.403, 0.398, 0.428], [0.311, 0.306, 0.338], [0.191, 0.002, -0.194]]),
    ("sunset", "stadiumfabric", [[0.639, 0.609, 0.536], [0.551, 0.538, 0.572], [0.326, 0.174, -0.033]]),
    ("sunset", "stadiumfabricauvent2", [[0.025, 0.016, 0.008], [0.511, 0.499, 0.514], [0.341, 0.138, -0.057]]),
    ("sunset", "stadiumfabricborderrubber", [[0.355, 0.326, 0.290], [0.493, 0.488, 0.515], [0.224, 0.046, -0.151]]),
    ("sunset", "stadiumfabricpool", [[0.084, 0.077, 0.053], [0.408, 0.394, 0.402], [0.172, -0.018, -0.217]]),
    ("sunset", "stadiumfabricstructure", [[0.069, 0.068, 0.067], [0.562, 0.552, 0.586], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumfan", [[0.006, -0.001, -0.013], [0.360, 0.349, 0.368], [0.162, -0.001, -0.173]]),
    ("sunset", "stadiumgrass", [[0.381, 0.376, 0.435], [0.386, 0.379, 0.369], [0.326, 0.123, -0.083]]),
    ("sunset", "stadiumgrass9m", [[0.632, 0.635, 0.678], [0.226, 0.210, 0.193], [0.199, -0.036, -0.125]]),
    ("sunset", "stadiumgrassocc", [[0.363, 0.357, 0.387], [0.309, 0.307, 0.343], [0.210, 0.020, -0.175]]),
    ("sunset", "stadiuminflatable", [[0.213, 0.204, 0.154], [0.402, 0.394, 0.420], [0.465, 0.316, 0.101]]),
    ("sunset", "stadiuminflatable2", [[0.108, 0.098, 0.073], [0.224, 0.217, 0.228], [0.180, -0.010, -0.210]]),
    ("sunset", "stadiuminflatablesnowtree", [[0.172, 0.155, 0.132], [0.460, 0.444, 0.461], [0.331, 0.074, -0.152]]),
    ("sunset", "stadiumpillar", [[0.022, 0.016, 0.006], [0.321, 0.305, 0.301], [0.631, 0.346, 0.085]]),
    ("sunset", "stadiumplatform", [[0.123, 0.099, 0.073], [0.197, 0.206, 0.210], [0.430, 0.105, -0.142]]),
    ("sunset", "stadiumplatformauventalpha", [[0.075, 0.073, 0.071], [0.557, 0.547, 0.580], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumplatformfabric", [[0.147, 0.144, 0.140], [0.561, 0.551, 0.584], [0.181, -0.008, -0.206]]),
    ("sunset", "stadiumplatformfabricunderwater", [[0.364, 0.352, 0.324], [0.551, 0.541, 0.575], [0.262, 0.047, -0.142]]),
    ("sunset", "stadiumplatformfloor", [[0.004, 0.004, -0.012], [0.326, 0.319, 0.341], [0.183, -0.006, -0.203]]),
    ("sunset", "stadiumplatformpillar", [[0.027, 0.023, 0.020], [0.266, 0.248, 0.229], [0.703, 0.502, 0.241]]),
    ("sunset", "stadiumplatformroadborder", [[0.109, 0.102, 0.086], [0.466, 0.460, 0.481], [0.232, 0.042, -0.159]]),
    ("sunset", "stadiumplatformspots", [[0.198, 0.171, 0.143], [0.529, 0.511, 0.534], [0.200, -0.002, -0.207]]),
    ("sunset", "stadiumplatformstands2", [[0.071, 0.067, 0.060], [0.567, 0.548, 0.572], [0.454, 0.235, -0.000]]),
    ("sunset", "stadiumplatformstructuregeneric", [[0.044, 0.043, 0.042], [0.552, 0.542, 0.575], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumracesignsrubber", [[0.298, 0.286, 0.243], [0.470, 0.463, 0.484], [0.200, 0.013, -0.168]]),
    ("sunset", "stadiumroad", [[0.193, 0.188, 0.151], [0.058, 0.055, 0.078], [0.267, 0.069, -0.125]]),
    ("sunset", "stadiumroadborder", [[0.117, 0.115, 0.093], [0.391, 0.389, 0.403], [0.203, 0.022, -0.172]]),
    ("sunset", "stadiumroadbordermetal", [[0.104, 0.099, 0.082], [0.188, 0.183, 0.192], [0.246, 0.061, -0.128]]),
    ("sunset", "stadiumroadborderrubber", [[0.087, 0.078, 0.060], [0.221, 0.222, 0.231], [0.557, 0.362, 0.120]]),
    ("sunset", "stadiumroadcircuitborder", [[0.191, 0.151, 0.116], [0.487, 0.443, 0.441], [0.142, -0.015, -0.179]]),
    ("sunset", "stadiumroaddetails", [[0.037, 0.035, 0.030], [0.305, 0.307, 0.318], [0.213, 0.064, -0.095]]),
    ("sunset", "stadiumroadgrid", [[0.048, 0.040, 0.029], [0.230, 0.236, 0.235], [0.662, 0.458, 0.208]]),
    ("sunset", "stadiumroadrace", [[0.173, 0.174, 0.143], [0.502, 0.496, 0.501], [0.179, -0.010, -0.208]]),
    ("sunset", "stadiumroadturbo", [[0.010, 0.009, -0.012], [0.221, 0.203, 0.213], [0.200, -0.002, -0.211]]),
    ("sunset", "stadiumscreen8x1a", [[0.464, 0.457, 0.472], [0.654, 0.643, 0.680], [0.183, -0.005, -0.202]]),
    ("sunset", "stadiumscreen8x1b", [[0.491, 0.487, 0.503], [0.635, 0.625, 0.662], [0.194, 0.010, -0.185]]),
    ("sunset", "stadiumscreen8x1c", [[0.498, 0.495, 0.512], [0.635, 0.625, 0.664], [0.183, 0.008, -0.177]]),
    ("sunset", "stadiumscreen8x1d", [[0.500, 0.499, 0.517], [0.644, 0.636, 0.673], [0.158, -0.018, -0.201]]),
    ("sunset", "stadiumsculptauvent2", [[0.005, -0.000, -0.010], [0.347, 0.330, 0.324], [0.581, 0.340, 0.096]]),
    ("sunset", "stadiumsculptgrassocc", [[0.314, 0.313, 0.362], [0.433, 0.419, 0.436], [0.185, -0.004, -0.200]]),
    ("sunset", "stadiumturboalpha", [[0.226, 0.214, 0.192], [0.538, 0.528, 0.559], [0.185, -0.006, -0.205]]),
    ("sunset", "stadiumturbospots", [[0.231, 0.224, 0.214], [0.416, 0.407, 0.438], [0.115, -0.041, -0.200]]),
    ("sunset", "stadiumturbostands2", [[0.094, 0.088, 0.078], [0.517, 0.508, 0.532], [0.295, 0.092, -0.112]]),
    ("sunset", "stadiumwarpauvent", [[0.596, 0.597, 0.591], [0.701, 0.692, 0.724], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumwarpauvent2", [[0.651, 0.651, 0.645], [0.636, 0.626, 0.658], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumwarpglass", [[0.571, 0.570, 0.571], [0.607, 0.598, 0.631], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumwarpgrass", [[0.610, 0.609, 0.604], [0.705, 0.695, 0.726], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumwarpgrassprelightgen", [[0.907, 0.900, 0.893], [0.475, 0.483, 0.521], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumwarpparking", [[0.697, 0.699, 0.692], [0.581, 0.572, 0.603], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumwarpparvis", [[0.674, 0.675, 0.673], [0.647, 0.638, 0.669], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumwarppub8x1e", [[0.381, 0.365, 0.361], [0.606, 0.590, 0.621], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumwarppub8x1g", [[-0.021, 0.024, 0.063], [0.399, 0.414, 0.467], [-0.015, -0.142, -0.281]]),
    ("sunset", "stadiumwarppub8x1i", [[0.487, 0.485, 0.486], [0.639, 0.628, 0.661], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumwarproute", [[0.652, 0.650, 0.647], [0.549, 0.533, 0.568], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumwarpspots", [[0.270, 0.249, 0.226], [0.575, 0.564, 0.590], [0.207, 0.023, -0.180]]),
    ("sunset", "stadiumwarpspotsglow", [[0.213, 0.203, 0.201], [0.448, 0.449, 0.492], [0.175, -0.012, -0.207]]),
    ("sunset", "stadiumwarpstands", [[0.765, 0.764, 0.768], [0.628, 0.619, 0.649], [0.180, -0.008, -0.206]]),
    ("sunset", "stadiumwarpstands2", [[0.418, 0.414, 0.420], [0.597, 0.586, 0.620], [0.180, -0.008, -0.206]]),
];

pub(crate) fn rgb(c: Rgb) -> Encoding {
    Encoding::Rgb { bias: c[0], sky: c[1], sun: c[2] }
}

/// Scale on a mood's fitted coefficients. Sunset: the fits leave our C15 render 10 to 20 % brighter on lightmapped
/// surfaces than the same view lit by the game's own atlas and than the original capture (TMVS 404, 408; measured in
/// update 1, strand D); A02 (426, 427) confirms it.
pub(crate) fn mood_gain(mood: &str) -> f32 {
    if mood == "sunset" { SUNSET_GAIN } else { 1.0 }
}

pub(crate) const SUNSET_GAIN: f32 = 0.85;

pub(crate) fn scaled(c: Rgb, gain: f32) -> Encoding {
    rgb(c.map(|row| row.map(|v| v * gain)))
}

/// Encoding for a material path in a mood (`"sunset"`/`"night"`, lowercase), if listed.
pub(crate) fn encoding(mood: &str, material_path: &str) -> Option<Encoding> {
    let stem = material_path.rsplit(['\\', '/']).next()?.to_ascii_lowercase();
    let stem = stem.strip_suffix(".material.gbx").unwrap_or(&stem);
    RGB.binary_search_by(|(m, k, _)| (*m, *k).cmp(&(mood, stem))).ok().map(|i| scaled(RGB[i].2, mood_gain(mood)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_sorted_and_found() {
        assert!(RGB.windows(2).all(|w| (w[0].0, w[0].1) < (w[1].0, w[1].1)));
        let (m, k, c) = RGB[0];
        assert_eq!(encoding(m, &format!("Stadium\\Media\\Material\\{k}.Material.Gbx")), Some(rgb(c)));
        assert_eq!(encoding("sunset", "Nothing.Material.Gbx"), None);
    }
}
