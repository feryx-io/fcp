from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.dial_plan_preview import DialPlanPreview
from ...models.error_response import ErrorResponse
from ...types import UNSET, Unset
from typing import cast



def _get_kwargs(
    *,
    dial: str,
    from_location: str | Unset = UNSET,

) -> dict[str, Any]:
    

    

    params: dict[str, Any] = {}

    params["dial"] = dial

    params["from_location"] = from_location


    params = {k: v for k, v in params.items() if v is not UNSET and v is not None}


    _kwargs: dict[str, Any] = {
        "method": "get",
        "url": "/api/v1/dial-plan/preview",
        "params": params,
    }


    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> DialPlanPreview | ErrorResponse:
    if response.status_code == 200:
        response_200 = DialPlanPreview.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[DialPlanPreview | ErrorResponse]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    *,
    client: AuthenticatedClient | Client,
    dial: str,
    from_location: str | Unset = UNSET,

) -> Response[DialPlanPreview | ErrorResponse]:
    """ GET /dial-plan/preview — what `dial` reaches for a caller at
    `from_location`.

    Args:
        dial (str):
        from_location (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[DialPlanPreview | ErrorResponse]
     """


    kwargs = _get_kwargs(
        dial=dial,
from_location=from_location,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    *,
    client: AuthenticatedClient | Client,
    dial: str,
    from_location: str | Unset = UNSET,

) -> DialPlanPreview | ErrorResponse | None:
    """ GET /dial-plan/preview — what `dial` reaches for a caller at
    `from_location`.

    Args:
        dial (str):
        from_location (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        DialPlanPreview | ErrorResponse
     """


    return sync_detailed(
        client=client,
dial=dial,
from_location=from_location,

    ).parsed

async def asyncio_detailed(
    *,
    client: AuthenticatedClient | Client,
    dial: str,
    from_location: str | Unset = UNSET,

) -> Response[DialPlanPreview | ErrorResponse]:
    """ GET /dial-plan/preview — what `dial` reaches for a caller at
    `from_location`.

    Args:
        dial (str):
        from_location (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[DialPlanPreview | ErrorResponse]
     """


    kwargs = _get_kwargs(
        dial=dial,
from_location=from_location,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    *,
    client: AuthenticatedClient | Client,
    dial: str,
    from_location: str | Unset = UNSET,

) -> DialPlanPreview | ErrorResponse | None:
    """ GET /dial-plan/preview — what `dial` reaches for a caller at
    `from_location`.

    Args:
        dial (str):
        from_location (str | Unset):

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        DialPlanPreview | ErrorResponse
     """


    return (await asyncio_detailed(
        client=client,
dial=dial,
from_location=from_location,

    )).parsed
