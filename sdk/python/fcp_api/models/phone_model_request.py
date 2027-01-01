from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PhoneModelRequest")



@_attrs_define
class PhoneModelRequest:
    """ A model as it is written; a `PUT` replaces it whole.

        Attributes:
            vendor (str): `yealink`, `polycom`, `grandstream`, `cisco`, `fanvil` or `snom`.
            name (str):
            aliases (list[str] | Unset): Other spellings that name it: a User-Agent's, a marketing name.
            line_keys (int | None | Unset): One when unset.
            blf (bool | Unset):
            video (bool | Unset):
            sidecar (bool | Unset):
            template_id (None | str | Unset): One of the tenant's templates. A platform model names none until
                templates can be the platform's (`docs/PHONE_MODELS.md` M2).
            discontinued (bool | Unset):
     """

    vendor: str
    name: str
    aliases: list[str] | Unset = UNSET
    line_keys: int | None | Unset = UNSET
    blf: bool | Unset = UNSET
    video: bool | Unset = UNSET
    sidecar: bool | Unset = UNSET
    template_id: None | str | Unset = UNSET
    discontinued: bool | Unset = UNSET





    def to_dict(self) -> dict[str, Any]:
        vendor = self.vendor

        name = self.name

        aliases: list[str] | Unset = UNSET
        if not isinstance(self.aliases, Unset):
            aliases = self.aliases



        line_keys: int | None | Unset
        if isinstance(self.line_keys, Unset):
            line_keys = UNSET
        else:
            line_keys = self.line_keys

        blf = self.blf

        video = self.video

        sidecar = self.sidecar

        template_id: None | str | Unset
        if isinstance(self.template_id, Unset):
            template_id = UNSET
        else:
            template_id = self.template_id

        discontinued = self.discontinued


        field_dict: dict[str, Any] = {}

        field_dict.update({
            "vendor": vendor,
            "name": name,
        })
        if aliases is not UNSET:
            field_dict["aliases"] = aliases
        if line_keys is not UNSET:
            field_dict["line_keys"] = line_keys
        if blf is not UNSET:
            field_dict["blf"] = blf
        if video is not UNSET:
            field_dict["video"] = video
        if sidecar is not UNSET:
            field_dict["sidecar"] = sidecar
        if template_id is not UNSET:
            field_dict["template_id"] = template_id
        if discontinued is not UNSET:
            field_dict["discontinued"] = discontinued

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        vendor = d.pop("vendor")

        name = d.pop("name")

        aliases = cast(list[str], d.pop("aliases", UNSET))


        def _parse_line_keys(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        line_keys = _parse_line_keys(d.pop("line_keys", UNSET))


        blf = d.pop("blf", UNSET)

        video = d.pop("video", UNSET)

        sidecar = d.pop("sidecar", UNSET)

        def _parse_template_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        template_id = _parse_template_id(d.pop("template_id", UNSET))


        discontinued = d.pop("discontinued", UNSET)

        phone_model_request = cls(
            vendor=vendor,
            name=name,
            aliases=aliases,
            line_keys=line_keys,
            blf=blf,
            video=video,
            sidecar=sidecar,
            template_id=template_id,
            discontinued=discontinued,
        )

        return phone_model_request

